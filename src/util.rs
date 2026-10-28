use accessibility_sys::{
    AXObserverGetRunLoopSource, AXUIElementRef, kAXFocusedWindowAttribute, kAXMinimizedAttribute,
    kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute, kAXWindowsAttribute,
};
use core::ptr::NonNull;
use objc2::rc::Retained;
use objc2_app_kit::NSScreen;
use objc2_core_foundation::CGPoint;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFNumber, CFNumberType, CFRetained, CFRunLoop, CFRunLoopMode,
    CFRunLoopSource, CFString, CFType, Type, kCFTypeArrayCallBacks,
};
use objc2_core_graphics::{CGDirectDisplayID, CGError};
use objc2_foundation::{NSNumber, NSPoint, NSRect, NSString, ns_string};
use std::{
    ffi::{CStr, OsStr, c_int, c_void},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr::null_mut,
};
use stdext::function_name;
use tracing::debug;

use crate::{
    errors::{Error, Result},
    manager::{AXUIElementCopyAttributeValue, ax_window_id},
    platform::{OSStatus, WinID},
};

/// Height of the display at the global origin.
///
/// The main display's Cocoa frame starts at `(0, 0)`, and its top edge is the
/// origin macOS uses for global top-left (`CGPoint`) coordinates. The CG↔Cocoa
/// Y-flip is therefore anchored to this one height; it is neither the union
/// height nor necessarily `NSScreen::screens()[0]`.
pub(crate) fn primary_screen_height(mtm: objc2::MainThreadMarker) -> f64 {
    primary_screen_height_from_frames(NSScreen::screens(mtm).iter().map(|screen| screen.frame()))
}

/// Picks the screen at Cocoa's global origin from an arbitrary display order.
fn primary_screen_height_from_frames(frames: impl IntoIterator<Item = NSRect>) -> f64 {
    let mut fallback = 0.0;
    let mut first = true;
    for frame in frames {
        if first {
            fallback = frame.size.height;
            first = false;
        }
        if frame.origin.x == 0.0 && frame.origin.y == 0.0 {
            return frame.size.height;
        }
    }
    fallback
}

/// Converts a global top-left y coordinate into Cocoa's global bottom-left y.
///
/// `primary_screen_height` is supplied rather than read here so callers can
/// share the exact anchor and tests can cover negative (above) and positive
/// (below) display origins without a window server.
pub(crate) fn appkit_y_from_cg(cg_y: f64, primary_screen_height: f64) -> f64 {
    primary_screen_height - cg_y
}

/// Converts a top-left rectangle's y origin into Cocoa's bottom-left y.
pub(crate) fn appkit_rect_y_from_cg(cg_top: f64, height: f64, primary_screen_height: f64) -> f64 {
    appkit_y_from_cg(cg_top + height, primary_screen_height)
}

/// Converts a global top-left point into Cocoa's global bottom-left space.
pub(crate) fn appkit_point_from_cg(point: CGPoint, primary_screen_height: f64) -> NSPoint {
    NSPoint::new(point.x, appkit_y_from_cg(point.y, primary_screen_height))
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod appkit_coordinate_tests {
    use super::*;
    use objc2_foundation::NSSize;

    /// A display whose Cocoa frame is above the primary display has a negative
    /// origin and contributes y values greater than the primary height here.
    #[test]
    fn appkit_y_uses_only_the_primary_screen_as_its_origin() {
        let primary_height = 1_000.0;
        for (cg_y, expected) in [
            (0.0, 1_000.0),
            (100.0, 900.0),
            (1_000.0, 0.0),
            (1_200.0, -200.0),
            (-300.0, 1_300.0),
        ] {
            assert_eq!(appkit_y_from_cg(cg_y, primary_height), expected);
        }
    }

    #[test]
    fn appkit_points_keep_x_and_flip_y_around_the_primary_screen() {
        let point = appkit_point_from_cg(CGPoint::new(250.0, 1_200.0), 1_000.0);
        assert_eq!(point.x, 250.0);
        assert_eq!(point.y, -200.0);
    }

    #[test]
    fn display_order_above_below_or_beside_never_replaces_the_primary_anchor() {
        let primary = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1_440.0, 900.0));
        let above = NSRect::new(NSPoint::new(0.0, 900.0), NSSize::new(1_920.0, 1_080.0));
        let below = NSRect::new(NSPoint::new(0.0, -1_200.0), NSSize::new(1_920.0, 1_080.0));
        let beside = NSRect::new(NSPoint::new(1_440.0, 0.0), NSSize::new(1_920.0, 1_080.0));

        for arrangement in [
            vec![primary, above, below, beside],
            vec![above, below, beside, primary],
            vec![below, beside, primary, above],
        ] {
            let anchor = primary_screen_height_from_frames(arrangement);
            assert_eq!(anchor, 900.0);
            assert_eq!(appkit_y_from_cg(-1_080.0, anchor), 1_980.0);
            assert_eq!(appkit_y_from_cg(1_500.0, anchor), -600.0);
            assert_eq!(appkit_y_from_cg(450.0, anchor), 450.0);
        }
    }

    #[test]
    fn appkit_rectangles_convert_their_bottom_edge() {
        assert_eq!(appkit_rect_y_from_cg(100.0, 40.0, 1_000.0), 860.0);
        assert_eq!(appkit_rect_y_from_cg(1_200.0, 60.0, 1_000.0), -260.0);
    }
}

/// Collect the application's published window endpoints through one shared
/// seam for startup, reconciliation and ownership checks.
fn published_application_windows<T>(
    listed: Result<Vec<T>>,
    mut read_window: impl FnMut(&str) -> Result<T>,
    same_window: impl Fn(&T, &T) -> bool,
) -> Result<Vec<T>> {
    // An unreadable AXWindows list is still an unknown inventory, even if a
    // supplementary endpoint works. Do not turn it into proof of absence.
    let mut windows = listed?;
    for attribute in ["AXFocusedWindow", "AXMainWindow"] {
        if let Ok(window) = read_window(attribute)
            && !windows.iter().any(|listed| same_window(listed, &window))
        {
            windows.push(window);
        }
    }
    Ok(windows)
}

/// Converts a floating-point pixel measurement into whole pixels.
///
/// Rounds rather than truncates, since truncating biases every derived
/// coordinate by up to a pixel and those errors compound through downstream
/// layout math. Clamped to `i32`'s range first, so the cast below cannot
/// truncate.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    reason = "clamped to i32's range and rounded above, so the cast is exact"
)]
pub fn round_px(value: f64) -> i32 {
    value
        .round()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

/// Parses a hexadecimal color into RGBA bytes.
///
/// Accepts six (`RRGGBB`) or eight (`RRGGBBAA`) hexadecimal digits, with an
/// optional leading `#` and surrounding whitespace. Anything else, including a
/// non-hexadecimal digit, returns `None`, so each caller decides its own
/// fallback instead of a malformed value being silently read as a color.
#[must_use]
pub fn parse_hex_color(value: &str) -> Option<(u8, u8, u8, u8)> {
    let trimmed = value.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !matches!(hex.len(), 6 | 8) || !hex.is_ascii() {
        return None;
    }
    let component = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some((
        component(0)?,
        component(2)?,
        component(4)?,
        if hex.len() == 8 { component(6)? } else { 255 },
    ))
}

/// Strongly typed RGBA color normalized to [0.0, 1.0].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color {
    pub const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);
    pub const TRANSPARENT: Self = Self::rgba(0.0, 0.0, 0.0, 0.0);

    #[must_use]
    pub const fn rgb(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    #[must_use]
    pub const fn rgba(r: f64, g: f64, b: f64, a: f64) -> Self {
        Self { r, g, b, a }
    }

    #[must_use]
    pub fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: f64::from(r) / 255.0,
            g: f64::from(g) / 255.0,
            b: f64::from(b) / 255.0,
            a: f64::from(a) / 255.0,
        }
    }

    /// Parses a hex string (`#RRGGBB` or `#RRGGBBAA`) into a [`Color`].
    #[must_use]
    pub fn parse_hex(value: &str) -> Option<Self> {
        parse_hex_color(value).map(|(r, g, b, a)| Self::from_u8(r, g, b, a))
    }

    #[must_use]
    pub const fn rgb_tuple(&self) -> (f64, f64, f64) {
        (self.r, self.g, self.b)
    }

    #[must_use]
    pub const fn rgba_array(&self) -> [f64; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// The color as an uppercase `#RRGGBBAA` string.
    ///
    /// This is the spelling configuration accepts, so diagnostics can report a
    /// color in a form an operator can paste back into `spool.setup`.
    #[must_use]
    pub fn to_hex(self) -> String {
        let component = |value: f64| {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the value is clamped to 0..=1 before scaling to 0..=255"
            )]
            let byte = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            byte
        };
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            component(self.r),
            component(self.g),
            component(self.b),
            component(self.a)
        )
    }
}

impl<'de> serde::Deserialize<'de> for Color {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::parse_hex(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "expected a color as #RRGGBB or #RRGGBBAA, got {raw:?}"
            ))
        })
    }
}

impl From<(f64, f64, f64)> for Color {
    fn from((r, g, b): (f64, f64, f64)) -> Self {
        Self::rgb(r, g, b)
    }
}

impl From<[f64; 4]> for Color {
    fn from([r, g, b, a]: [f64; 4]) -> Self {
        Self::rgba(r, g, b, a)
    }
}

impl From<Color> for (f64, f64, f64) {
    fn from(c: Color) -> Self {
        c.rgb_tuple()
    }
}

impl From<Color> for [f64; 4] {
    fn from(c: Color) -> Self {
        c.rgba_array()
    }
}

#[derive(Debug)]
pub struct AXUIWrapper;
unsafe impl objc2_core_foundation::Type for AXUIWrapper {}

impl AXUIWrapper {
    /// Converts `self` into a raw mutable pointer of type `T`.
    ///
    /// # Type Parameters
    ///
    /// * `T` - The target type for the raw pointer.
    ///
    /// # Returns
    ///
    /// A raw mutable pointer to `T`.
    pub fn as_ptr<T>(&self) -> *mut T {
        NonNull::from(self).cast::<T>().as_ptr()
    }

    /// Converts a raw mutable pointer of type `T` into a `NonNull<Self>`.
    ///
    /// # Type Parameters
    ///
    /// * `T` - The type of the input raw pointer.
    ///
    /// # Arguments
    ///
    /// * `ptr` - The raw mutable pointer.
    ///
    /// # Returns
    ///
    /// `Ok(NonNull<Self>)` if the pointer is not null, otherwise `Err(Error)`.
    pub fn from_ptr<T>(ptr: *mut T) -> Result<NonNull<Self>> {
        NonNull::new(ptr)
            .map(std::ptr::NonNull::cast)
            .ok_or(Error::InvalidInput(format!(
                "{}: nullptr passed.",
                function_name!()
            )))
    }

    /// Wraps an already retained raw pointer of type `T` into a `CFRetained<Self>`.
    /// Use this for Create/Copy results: it consumes their existing owned
    /// reference without incrementing the count. Borrowed results use `retain`.
    ///
    /// # Type Parameters
    ///
    /// * `T` - The type of the input raw pointer.
    ///
    /// # Arguments
    ///
    /// * `ptr` - The already retained raw mutable pointer.
    ///
    /// # Returns
    ///
    /// `Ok(CFRetained<Self>)` if the pointer is valid, otherwise `Err(Error)`.
    pub fn from_retained<T>(ptr: *mut T) -> Result<CFRetained<Self>> {
        let ptr = Self::from_ptr(ptr)?;
        Ok(unsafe { CFRetained::from_raw(ptr) })
    }

    /// Retains a raw pointer of type `T` and wraps it into a `CFRetained<Self>`.
    /// This function increments the retention count.
    ///
    /// # Type Parameters
    ///
    /// * `T` - The type of the input raw pointer.
    ///
    /// # Arguments
    ///
    /// * `ptr` - The raw mutable pointer to retain.
    ///
    /// # Returns
    ///
    /// `Ok(CFRetained<Self>)` if the pointer is valid, otherwise `Err(Error)`.
    pub fn retain<T>(ptr: *mut T) -> Result<CFRetained<Self>> {
        let ptr = Self::from_ptr(ptr)?;
        Ok(unsafe { ptr.as_ref() }.retain())
    }
}

impl<T> std::convert::AsRef<T> for AXUIWrapper {
    /// Provides a shared reference to the inner data as type `T`.
    ///
    /// # Returns
    ///
    /// A shared reference to `T`.
    fn as_ref(&self) -> &T {
        let ptr = NonNull::from(self).cast();
        unsafe { ptr.as_ref() }
    }
}

impl std::fmt::Display for AXUIWrapper {
    /// Formats the `AXUIWrapper` for display, showing the raw pointer value.
    ///
    /// # Arguments
    ///
    /// * `f` - The formatter.
    ///
    /// # Returns
    ///
    /// A `std::fmt::Result`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_ptr::<AXUIElementRef>())
    }
}

pub trait AXUIAttributes {
    fn subrole(&self) -> Result<String> {
        let axname = CFString::from_static_str(kAXSubroleAttribute);
        self.get_attribute::<CFString>(&axname)
            .map(|value| value.to_string())
    }

    fn role(&self) -> Result<String> {
        let axname = CFString::from_static_str(kAXRoleAttribute);
        self.get_attribute::<CFString>(&axname)
            .map(|value| value.to_string())
    }

    fn title(&self) -> Result<String> {
        let axname = CFString::from_static_str(kAXTitleAttribute);
        self.get_attribute::<CFString>(&axname)
            .map(|value| value.to_string())
    }

    fn minimized(&self) -> Result<bool> {
        let axname = CFString::from_static_str(kAXMinimizedAttribute);
        self.get_attribute::<CFBoolean>(&axname)
            .map(|value| CFBoolean::value(&value))
    }

    fn full_screen(&self) -> Result<bool> {
        let axname = CFString::from_str("AXFullScreen");
        self.get_attribute::<CFBoolean>(&axname)
            .map(|value| CFBoolean::value(&value))
    }

    fn focused_window_id(&self) -> Result<WinID> {
        let axname = CFString::from_static_str(kAXFocusedWindowAttribute);
        self.get_attribute::<AXUIWrapper>(&axname)
            .and_then(|focused| ax_window_id(focused.as_ptr()))
    }

    fn windows(&self) -> Result<Vec<CFRetained<AXUIWrapper>>> {
        let axname = CFString::from_static_str(kAXWindowsAttribute);
        let array = self.get_attribute::<CFArray<AXUIWrapper>>(&axname)?;
        published_application_windows(
            Ok(array.to_vec()),
            |name| self.get_attribute::<AXUIWrapper>(&CFString::from_str(name)),
            |left, right| {
                let left: &CFType = left.as_ref();
                let right: &CFType = right.as_ref();
                left == right
            },
        )
    }

    fn get_attribute<T: Type>(&self, name: &CFRetained<CFString>) -> Result<CFRetained<T>>;
}

impl AXUIAttributes for CFRetained<AXUIWrapper> {
    fn get_attribute<T: Type>(&self, name: &CFRetained<CFString>) -> Result<CFRetained<T>> {
        let mut attribute: *mut CFType = null_mut();
        unsafe { AXUIElementCopyAttributeValue(self.as_ptr(), name, &mut attribute) }
            .to_result(function_name!())?;
        NonNull::new(attribute)
            .map(|ptr| unsafe { CFRetained::from_raw(ptr.cast()) })
            .ok_or(Error::InvalidInput(format!(
                "nullptr while getting attribute {name}.",
            )))
    }
}

/// Creates a new `CFArray` from a slice of values and a specified `CFNumberType`.
///
/// # Type Parameters
///
/// * `T` - The type of the values in the input slice.
///
/// # Arguments
///
/// * `values` - A slice containing the values to be added to the array.
/// * `cftype` - The `CFNumberType` representing the type of numbers in the array.
///
/// # Returns
///
/// `Ok(CFRetained<CFArray>)` with the created array if successful, otherwise `Err(Error)`.
pub fn create_array<T>(values: &[T], cftype: CFNumberType) -> Result<CFRetained<CFArray>> {
    let numbers = values
        .iter()
        .filter_map(|value: &T| unsafe {
            CFNumber::new(None, cftype, NonNull::from(value).as_ptr().cast())
        })
        .collect::<Vec<_>>();

    let mut ptrs = numbers
        .iter()
        .map(|num| NonNull::from(&**num).as_ptr() as *const c_void)
        .collect::<Vec<_>>();

    unsafe {
        CFArray::new(
            None,
            ptrs.as_mut_ptr(),
            numbers.len().try_into()?,
            &raw const kCFTypeArrayCallBacks,
        )
    }
    .ok_or(Error::InvalidInput(format!(
        "{}: can not create an array.",
        function_name!()
    )))
}

/// Retrieves the `CFRunLoopSource` associated with an `AXObserver`.
///
/// # Arguments
///
/// * `observer` - A reference to the `AXUIWrapper` wrapping the `AXObserverRef`.
///
/// # Returns
///
/// `Some(&CFRunLoopSource)` if a run loop source is found, otherwise `None`.
fn run_loop_source(observer: &AXUIWrapper) -> Option<&CFRunLoopSource> {
    let ptr = NonNull::new(unsafe { AXObserverGetRunLoopSource(observer.as_ptr()) })?;
    Some(unsafe { ptr.cast::<CFRunLoopSource>().as_ref() })
}

/// Adds the `CFRunLoopSource` of an `AXObserver` to the main run loop.
///
/// # Arguments
///
/// * `observer` - A reference to the `AXUIWrapper` wrapping the `AXObserverRef`.
/// * `mode` - An optional `CFRunLoopMode` for adding the source.
///
/// # Returns
///
/// `Ok(())` if the run loop source is added successfully, otherwise `Err(Error)`.
pub fn add_run_loop(observer: &AXUIWrapper, mode: Option<&CFRunLoopMode>) -> Result<()> {
    let run_loop = run_loop_source(observer);

    match CFRunLoop::main() {
        Some(main_loop) if run_loop.is_some() => {
            debug!(
                "add runloop: {run_loop:?} observer {:?}",
                observer.as_ptr::<CFRunLoopSource>(),
            );
            CFRunLoop::add_source(&main_loop, run_loop, mode);
            Ok(())
        }
        _ => Err(Error::PermissionDenied(format!(
            "Unable to register run loop source for observer {:?} ",
            observer.as_ptr::<CFRunLoopSource>(),
        ))),
    }
}

/// Invalidates and removes the `CFRunLoopSource` of an `AXObserver` from the main run loop.
///
/// # Arguments
///
/// * `observer` - A reference to the `AXUIWrapper` wrapping the `AXObserverRef`.
pub fn remove_run_loop(observer: &AXUIWrapper) {
    if let Some(run_loop_source) = run_loop_source(observer) {
        debug!(
            "removing runloop: {run_loop_source:?} observer {:?}",
            observer.as_ptr::<CFRunLoopSource>(),
        );
        CFRunLoopSource::invalidate(run_loop_source);
    }
}

/// Returns the path of the current executable.
#[must_use]
pub fn exe_path() -> Option<PathBuf> {
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {
        fn _NSGetExecutablePath(buf: *mut u8, buf_size: *mut u32) -> c_int;
    }

    let mut path_buf = [0_u8; 4096];

    let mut path_buf_size = u32::try_from(path_buf.len()).ok()?;
    let path = unsafe { _NSGetExecutablePath(path_buf.as_mut_ptr(), &raw mut path_buf_size) == 0 }
        .then(|| CStr::from_bytes_until_nul(&path_buf).ok())??;
    Some(OsStr::from_bytes(path.to_bytes()).into())
}

#[cfg(feature = "lua")]
pub fn symlink_target(path: &std::path::Path) -> Option<PathBuf> {
    if let Ok(metadata) = std::fs::symlink_metadata(path)
        && metadata.file_type().is_symlink()
        && let Ok(target) = std::fs::canonicalize(path)
    {
        Some(target)
    } else {
        None
    }
}

pub trait MacResult {
    fn to_result(self, place: &str) -> Result<()>;
}

impl MacResult for OSStatus {
    fn to_result(self, place: &str) -> Result<()> {
        match self {
            0 => Ok(()),
            err => Err(Error::macos(place, err)),
        }
    }
}

impl MacResult for CGError {
    fn to_result(self, place: &str) -> Result<()> {
        match self {
            CGError::Success => Ok(()),
            err => Err(Error::Generic(format!(
                "{place}: MacOS Error Code: {err:?}"
            ))),
        }
    }
}

/// The `CGDirectDisplayID` an `NSScreen` publishes under its
/// `NSScreenNumber` device-description key.
///
/// This is the one mapping from an `NSScreen` to the display id used across
/// the daemon; callers layer their own filtering, ordering and dedup on top.
pub fn screen_display_id(screen: &NSScreen) -> Option<u32> {
    let description = screen.deviceDescription();
    let numbers = unsafe { description.cast_unchecked::<NSString, NSNumber>() };
    numbers
        .objectForKey(ns_string!("NSScreenNumber"))
        .map(|id| id.as_u32())
}

pub fn read_screen_property<F, R>(
    screens: &Retained<objc2_foundation::NSArray<NSScreen>>,
    display_id: CGDirectDisplayID,
    getter: F,
) -> Option<R>
where
    F: Fn(Retained<NSScreen>) -> R,
{
    screens
        .iter()
        .find_map(|screen| (screen_display_id(&screen) == Some(display_id)).then(|| getter(screen)))
}

#[cfg(test)]
mod ax_ownership_tests {
    use accessibility_sys::{AXValueCreate, kAXValueTypeCGPoint};
    use objc2_core_foundation::{CFGetRetainCount, CGPoint};

    use super::*;

    #[test]
    fn created_ax_values_transfer_exactly_one_owned_reference() {
        let mut point = CGPoint::new(123.0, 456.0);
        let raw = unsafe {
            AXValueCreate(
                kAXValueTypeCGPoint,
                NonNull::from(&mut point).as_ptr().cast(),
            )
        };
        let probe = AXUIWrapper::retain(raw).unwrap();
        let before = CFGetRetainCount(Some(probe.as_ref()));
        let owned = AXUIWrapper::from_retained(raw).unwrap();
        assert_eq!(CFGetRetainCount(Some(probe.as_ref())), before);
        drop(owned);
        assert_eq!(CFGetRetainCount(Some(probe.as_ref())), before - 1);
    }

    #[test]
    fn borrowed_ax_values_keep_their_owners_reference() {
        let mut point = CGPoint::new(321.0, 654.0);
        let raw = unsafe {
            AXValueCreate(
                kAXValueTypeCGPoint,
                NonNull::from(&mut point).as_ptr().cast(),
            )
        };
        let owned = AXUIWrapper::from_retained(raw).unwrap();
        let before = CFGetRetainCount(Some(owned.as_ref()));
        let borrowed = AXUIWrapper::retain(raw).unwrap();
        assert_eq!(CFGetRetainCount(Some(owned.as_ref())), before + 1);
        drop(borrowed);
        assert_eq!(CFGetRetainCount(Some(owned.as_ref())), before);
    }
}

#[cfg(test)]
mod published_window_tests {
    use super::*;

    #[test]
    fn inactive_application_retains_its_focused_window_when_ax_windows_is_empty() {
        let windows = published_application_windows(
            Ok(Vec::new()),
            |attribute| {
                assert!(matches!(attribute, "AXFocusedWindow" | "AXMainWindow"));
                Ok(3201)
            },
            |a, b| a == b,
        )
        .unwrap();
        assert_eq!(windows, vec![3201]);
    }

    #[test]
    fn partial_publications_merge_without_duplicating_listed_windows() {
        let windows = published_application_windows(
            Ok(vec![1]),
            |attribute| Ok(if attribute == "AXFocusedWindow" { 1 } else { 2 }),
            |a, b| a == b,
        )
        .unwrap();
        assert_eq!(windows, vec![1, 2]);
    }

    #[test]
    fn optional_publication_failures_preserve_the_list_but_not_a_failed_inventory() {
        let windows = published_application_windows(
            Ok(vec![1]),
            |_| Err(Error::InvalidWindow),
            |a, b| a == b,
        )
        .unwrap();
        assert_eq!(windows, vec![1]);
        let result = published_application_windows::<i32>(
            Err(Error::InvalidWindow),
            |_| panic!("failed inventory must stay unknown"),
            |a, b| a == b,
        );
        assert!(result.is_err());
    }
}

#[cfg(test)]
mod hex_color_tests {
    use super::*;

    #[test]
    fn parses_six_and_eight_digit_colors_with_or_without_a_hash() {
        assert_eq!(parse_hex_color("#89b4fa"), Some((0x89, 0xb4, 0xfa, 0xff)));
        assert_eq!(parse_hex_color("89b4fa"), Some((0x89, 0xb4, 0xfa, 0xff)));
        assert_eq!(parse_hex_color("#000000"), Some((0, 0, 0, 0xff)));
        assert_eq!(parse_hex_color("#FF800080"), Some((0xff, 0x80, 0x00, 0x80)));
        assert_eq!(parse_hex_color("00000080"), Some((0, 0, 0, 0x80)));
    }

    #[test]
    fn trims_surrounding_whitespace_before_parsing() {
        assert_eq!(
            parse_hex_color("  #FF8000  "),
            Some((0xff, 0x80, 0x00, 0xff))
        );
    }

    #[test]
    fn rejects_any_other_length_or_non_hexadecimal_digit() {
        for value in ["", "#", "#FFF", "#FF", "FF0000FF00", "ZZZZZZ", "GG0000"] {
            assert_eq!(parse_hex_color(value), None, "{value:?}");
        }
    }

    #[test]
    fn rejects_non_ascii_input_without_panicking() {
        for value in [
            "\u{4e2d}\u{6587}",
            "#\u{4e2d}\u{6587}",
            "\u{1f4a1}ab",
            "a\u{e9}bcd",
        ] {
            assert_eq!(parse_hex_color(value), None, "{value:?}");
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod color_tests {
    use super::*;

    #[test]
    fn color_constants_and_constructors() {
        assert_eq!(Color::WHITE, Color::rgba(1.0, 1.0, 1.0, 1.0));
        assert_eq!(Color::BLACK, Color::rgba(0.0, 0.0, 0.0, 1.0));
        assert_eq!(Color::TRANSPARENT, Color::rgba(0.0, 0.0, 0.0, 0.0));
        assert_eq!(Color::rgb(0.5, 0.25, 0.125).rgb_tuple(), (0.5, 0.25, 0.125));
        assert_eq!(
            Color::rgba(0.5, 0.25, 0.125, 0.8).rgba_array(),
            [0.5, 0.25, 0.125, 0.8]
        );
    }

    #[test]
    fn color_parse_hex() {
        assert_eq!(Color::parse_hex("#ffffff"), Some(Color::WHITE));
        assert_eq!(Color::parse_hex("#000000"), Some(Color::BLACK));
        assert_eq!(Color::parse_hex("broken"), None);
    }

    #[test]
    fn color_conversions() {
        let c = Color::rgba(0.2, 0.4, 0.6, 0.8);
        let tuple: (f64, f64, f64) = c.into();
        assert_eq!(tuple, (0.2, 0.4, 0.6));
        let arr: [f64; 4] = c.into();
        assert_eq!(arr, [0.2, 0.4, 0.6, 0.8]);
        assert_eq!(Color::from((0.2, 0.4, 0.6)), Color::rgb(0.2, 0.4, 0.6));
        assert_eq!(Color::from([0.2, 0.4, 0.6, 0.8]), c);
    }

    #[test]
    fn color_round_trips_through_the_hex_spelling_configuration_accepts() {
        for (hex, color) in [
            ("#0F0F0F8C", Color::from_u8(0x0F, 0x0F, 0x0F, 0x8C)),
            ("#FFFFFF38", Color::from_u8(0xFF, 0xFF, 0xFF, 0x38)),
            ("#00000000", Color::TRANSPARENT),
        ] {
            assert_eq!(Color::parse_hex(hex), Some(color));
            assert_eq!(color.to_hex(), hex);
        }
        assert_eq!(
            Color::rgba(2.0, -1.0, 0.5, 0.5).to_hex(),
            "#FF008080",
            "a value outside the unit range is clamped, never wrapped"
        );
    }

    #[test]
    fn a_color_deserializes_from_configuration_hex_and_rejects_anything_else() {
        assert_eq!(
            serde_json::from_str::<Color>("\"#FFFFFF38\"").expect("valid color"),
            Color::from_u8(0xFF, 0xFF, 0xFF, 0x38)
        );
        assert_eq!(
            serde_json::from_str::<Color>("\"000000\"").expect("a missing # and alpha"),
            Color::BLACK
        );
        let error = serde_json::from_str::<Color>("\"broken\"").expect_err("invalid color");
        assert!(
            error.to_string().contains("#RRGGBB"),
            "the error must state the accepted spellings: {error}"
        );
    }
}
