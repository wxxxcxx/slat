use accessibility_sys::{
    AXUIElementCreateApplication, AXUIElementGetPid, AXUIElementIsAttributeSettable,
    AXUIElementRef, AXValueCreate, AXValueGetValue, kAXCloseButtonAttribute,
    kAXErrorAttributeUnsupported, kAXErrorNoValue, kAXMinimizeButtonAttribute, kAXParentAttribute,
    kAXPositionAttribute, kAXRaiseAction, kAXSizeAttribute, kAXValueTypeCGPoint,
    kAXValueTypeCGSize,
};
use bevy::ecs::component::Component;
use bevy::math::IRect;
use core::ptr::NonNull;
use derive_more::{DerefMut, with_trait::Deref};
use mockall::automock;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFHash, CFNumber, CFRetained, CFString, CFType, CGPoint,
    CGRect, CGSize, kCFBooleanFalse, kCFBooleanTrue,
};
use objc2_core_graphics::CGError;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::Duration;
use stdext::function_name;
use stdext::sync::rw_lock::RwLockExt;
use tracing::{Level, debug, instrument, trace, warn};

use super::skylight::{
    _AXUIElementGetWindow, _SLPSSetFrontProcessWithOptions, AXUIElementPerformAction,
    AXUIElementSetAttributeValue, SLPSPostEventRecordTo, SLSGetWindowBounds, SLSMainConnectionID,
    SLSOrderWindow,
};
use crate::config::Config;
use crate::errors::{Error, Result};
use crate::manager::padding::{WindowPadding, native_origin, native_size, padded_frame};
use crate::manager::{Origin, Size, irect_from};
use crate::platform::{Pid, ProcessSerialNumber, WinID, WindowIncarnation, macos_major_version};
use crate::util::{AXUIAttributes, AXUIWrapper, MacResult};
use crate::window_policy::{self, Admission, InitialPlacement, LayoutDecision, Parent};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct EnhancedUiKey {
    pid: Pid,
    application_incarnation: WindowIncarnation,
}

impl EnhancedUiKey {
    fn new(pid: Pid, application_incarnation: WindowIncarnation) -> Self {
        Self {
            pid,
            application_incarnation,
        }
    }
}

#[derive(Debug)]
struct EnhancedUiState {
    depth: usize,
    restore: bool,
}

impl EnhancedUiState {
    fn new(restore: bool) -> Self {
        Self { depth: 1, restore }
    }

    fn acquire(&mut self) {
        self.depth += 1;
    }

    /// Returns whether the attribute must be restored when this was the final lease.
    fn release(&mut self) -> Option<bool> {
        self.depth = self.depth.saturating_sub(1);
        (self.depth == 0).then_some(self.restore)
    }
}

/// Active `AXEnhancedUserInterface` leases, keyed by the exact AX application
/// identity. The mutex deliberately covers the first AX read/write and the last
/// restore so two concurrent first users cannot both toggle the same app, and a
/// reused PID cannot inherit state from an earlier application object.
static ENHANCED_UI_STATES: LazyLock<Mutex<HashMap<EnhancedUiKey, EnhancedUiState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn acquire_enhanced_ui_state(
    states: &Mutex<HashMap<EnhancedUiKey, EnhancedUiState>>,
    key: EnhancedUiKey,
    first_acquire: impl FnOnce() -> bool,
) {
    let mut states = states
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match states.entry(key) {
        std::collections::hash_map::Entry::Occupied(mut entry) => entry.get_mut().acquire(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(EnhancedUiState::new(first_acquire()));
        }
    }
}

fn release_enhanced_ui_state(
    states: &Mutex<HashMap<EnhancedUiKey, EnhancedUiState>>,
    key: EnhancedUiKey,
    restore: impl FnOnce(),
) {
    let mut states = states
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(state) = states.get_mut(&key) else {
        return;
    };
    let Some(should_restore) = state.release() else {
        return;
    };
    if should_restore {
        restore();
    }
    states.remove(&key);
}

struct EnhancedUiLease {
    key: EnhancedUiKey,
    application: CFRetained<AXUIWrapper>,
}

/// macOS may partially apply an AX width increase when the requested right edge
/// would be far outside the display. Moving the partial result left by the
/// missing width before retrying gives `WindowServer` enough offscreen room.
///
/// Only retry when the first attempt actually grew the window. Fixed-size apps
/// otherwise look identical to this failure mode and must not be moved offscreen.
fn resize_staging_origin(
    previous_frame: IRect,
    actual_frame: IRect,
    target_width: i32,
) -> Option<Origin> {
    let actual_width = actual_frame.width();
    (actual_width > previous_frame.width() && actual_width < target_width).then(|| {
        actual_frame
            .min
            .with_x(actual_frame.min.x - (target_width - actual_width))
    })
}

/// Whether a focus-without-raise request would change the native key window.
///
/// A click can arrive on the window that is already focused. Re-sending the
/// private key-window event sequence in that case interrupts `AppKit`'s mouse
/// tracking, so a drag inside the window looks like a failed click and some
/// applications briefly flash their window controls.
fn focus_without_raise_changes_focus(
    target_id: WinID,
    target_psn: ProcessSerialNumber,
    focused_id: WinID,
    focused_psn: ProcessSerialNumber,
) -> bool {
    target_id != focused_id || target_psn != focused_psn
}

fn observe_geometry_write_result(
    operation: &'static str,
    write_result: Result<()>,
    observe: impl FnOnce() -> Result<IRect>,
) -> Result<IRect> {
    let observed_result = observe();
    match (write_result, observed_result) {
        (Ok(()), observed) => observed,
        (Err(write_error), Ok(observed)) => {
            warn!(%write_error, operation, ?observed, "AX geometry request only partially succeeded");
            Err(write_error)
        }
        (Err(write_error), Err(observe_error)) => {
            warn!(%observe_error, operation, "unable to read back failed AX geometry request");
            Err(write_error)
        }
    }
}

/// What is already delivering a focus change to the application.
///
/// Making one specific window key inside a running application takes a
/// synthesized left-click posted into that application's event stream
/// ([`WindowOS::make_key_window`]). The synthesized click stands in for a click
/// the user did not make, so it must never be added to one the user did make:
/// two presses and one release leave the application holding a button it never
/// saw released, and the next pointer movement is then a drag
/// ([ADR 0055](../../docs/adr/0055-a-pointer-press-is-not-answered-with-a-synthesized-click.md)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusDelivery {
    /// The user's own pointer press lands on the target window, so `AppKit` turns
    /// that press into the key-window change by itself.
    PointerPress,
    /// Nothing outside Spool delivers this focus: a command, an automatic
    /// restoration, or a hover asked for it, so only the synthesized click can
    /// make the target window key.
    NoPointerPress,
}

impl FocusDelivery {
    /// Whether the synthesized click still has to be posted.
    fn needs_synthesized_click(self) -> bool {
        matches!(self, Self::NoPointerPress)
    }
}

#[automock]
pub trait WindowApi: Send + Sync {
    fn default_floating(&self) -> bool;
    fn id(&self) -> WinID;
    fn incarnation(&self) -> WindowIncarnation;
    /// Whether this entity is currently presented through its own surface, so a
    /// geometry write or a raise reaches the window the entity stands for.
    ///
    /// This is the question callers actually have. An application that presents
    /// one logical window through several native surfaces (a native tab group)
    /// moves which surface is shown without the entity changing; asking "is this
    /// one mine" keeps that fact inside the backend.
    ///
    /// `Ok(false)` is an ordinary state, not a fault: a different surface is
    /// being shown and this one belongs to the application. `Err` means the
    /// control target could not be established, which a caller must not read as
    /// "not presented" — the two need different handling.
    fn is_presenting(&self) -> Result<bool>;
    /// The backend's write-through frame cache: the last frame a write or a
    /// readback left here, kept so the write path can answer immediately
    /// without a fresh AX read. It is not a logical truth — a consumer that
    /// must follow the real surface reads `ObservedWindowFrame` instead. The
    /// only logical readers are the native-handle admission probe and the
    /// Space-handover continuity seed, both of which hold a raw `Window` and no
    /// ECS entity.
    fn cached_frame(&self) -> IRect;
    fn element(&self) -> Option<CFRetained<AXUIWrapper>>;
    fn title(&self) -> Result<String>;
    /// Reads only the retained title. Never fetches AX data on a cache miss.
    fn retained_title(&self) -> Option<String>;
    /// Drops the cached title so the next [`Self::title`] reads it afresh.
    /// Called when the app reports the title changed.
    fn invalidate_title(&self);
    fn child_role(&self) -> Result<bool>;
    fn role(&self) -> Result<String>;
    fn subrole(&self) -> Result<String>;
    fn is_minimized(&self) -> bool;
    /// Reads the native fullscreen attribute without collapsing an AX failure
    /// into `false`.
    fn try_is_full_screen(&self) -> Result<bool>;
    fn is_movable(&self) -> Result<bool>;
    fn is_resizable(&self) -> Result<bool>;
    /// Whether the window carries system chrome (a close or minimize button).
    /// Recorded while the candidate was admitted, so the layout decision does
    /// not pay for a second AX read. `None` is unknown, not "no chrome".
    fn system_chrome(&self) -> Option<bool>;
    /// Requests a new origin and returns the frame read back from AX.
    fn reposition(&mut self, origin: Origin) -> Result<IRect>;
    /// Resizes a frame whose origin is intended to stay fixed. The common
    /// path performs one size write; if AX moves the window as a side effect,
    /// the origin is restored before the final confirmed frame is returned.
    fn resize_preserving_origin(&mut self, frame: IRect) -> Result<IRect>;
    /// Applies a complete target frame and returns the frame confirmed by AX.
    fn set_frame(&mut self, frame: IRect) -> Result<IRect>;
    fn update_frame(&mut self) -> Result<IRect>;
    fn focus_without_raise(
        &self,
        psn: ProcessSerialNumber,
        currently_focused: &Window,
        focused_psn: ProcessSerialNumber,
        delivery: FocusDelivery,
    ) -> Result<()>;
    fn focus_with_raise(&self, psn: ProcessSerialNumber, delivery: FocusDelivery) -> Result<()>;
    /// Orders this exact window in front at the `WindowServer` compositor level.
    ///
    /// Unlike [`Self::focus_with_raise`], this neither activates the owning
    /// application nor treats an accessibility action's return value as order
    /// evidence. Callers must re-read the session order before considering the
    /// repair successful.
    fn raise_to_front(&self) -> Result<()>;
    /// Raises the window in the OS z-order without changing focus. Used to
    /// shuffle the floating-vs-tiled tier order. Best-effort: AX raise can't
    /// lift a window above another app's frontmost window.
    fn raise_without_focus(&self);
    fn pid(&self) -> Result<Pid>;
    fn set_padding(&mut self, padding: WindowPadding);
    /// The padding this window's geometry is reported in.
    fn padding(&self) -> WindowPadding;
}

#[derive(Component, Deref, DerefMut)]
pub struct Window(Box<dyn WindowApi>);

impl Window {
    pub fn new(window: Box<dyn WindowApi>) -> Self {
        Window(window)
    }

    /// `floating` is the placement preference: `Some(false)` is a request for
    /// tiling, and only a statement that exists can override the automatic
    /// standard/chrome-less preferences. A stated float short-circuits before
    /// the capability reads.
    pub(crate) fn layout_decision(
        &self,
        floating: Option<bool>,
        standard: Option<bool>,
    ) -> LayoutDecision {
        if floating == Some(true) {
            return window_policy::placement(None, None, None, floating, standard);
        }
        window_policy::placement(
            self.is_movable().ok(),
            self.is_resizable().ok(),
            self.system_chrome(),
            floating,
            standard,
        )
    }

    /// Whether this window can occupy a column at all. Used where the caller is
    /// already acting on an explicit request to tile it.
    pub(crate) fn capability_decision(&self) -> LayoutDecision {
        window_policy::capability(self.is_movable().ok(), self.is_resizable().ok())
    }
}

/// Retrieves the window ID (`WinID`) from an `AXUIElementRef`.
///
/// # Arguments
///
/// * `element_ref` - The `AXUIElementRef` to extract the window ID from.
///
/// # Returns
///
/// `Ok(WinID)` with the window ID if successful, otherwise `Err(Error)`.
pub fn ax_window_id(element_ref: AXUIElementRef) -> Result<WinID> {
    try_ax_window_id(element_ref).ok_or_else(|| {
        Error::InvalidInput(format!(
            "{}: Unable to get window id from element {element_ref:?}.",
            function_name!()
        ))
    })
}

/// Allocation-free variant of [`ax_window_id`].
///
/// Incremental remote-token discovery discards nearly every result, so the
/// error path must not format a message it will only drop.
pub fn try_ax_window_id(element_ref: AXUIElementRef) -> Option<WinID> {
    let ptr = NonNull::new(element_ref)?;
    let mut window_id: WinID = 0;
    if unsafe { _AXUIElementGetWindow(ptr.as_ptr(), &mut window_id) } != 0 || window_id == 0 {
        return None;
    }
    Some(window_id)
}

pub(crate) fn ax_window_incarnation(element: &AXUIWrapper) -> WindowIncarnation {
    let element: &CFType = element.as_ref();
    CFHash(Some(element)) as WindowIncarnation
}

// const CPS_ALL_WINDOWS: u32 = 0x100;
const CPS_USER_GENERATED: u32 = 0x200;
// const CPS_NO_WINDOWS: u32 = 0x400;

/// The application-owned chrome object this window is controlled through.
///
/// Re-resolvable rather than resolved once: the application destroys that object
/// when the tab bar stops being needed (Finder collapses it at one tab) and
/// replaces it when it reparents chrome to another AX root. A set-once cache
/// would park every geometry commit for the window as soon as the object died.
///
/// Because re-resolution is the point, "no object" is two different states.
/// `Absent` is a window that never published one; `Lost` is a window that had
/// one and may be handed another, so only `Lost` keeps asking.
#[derive(Debug, Default)]
enum RetainedAnchor {
    #[default]
    Unenumerated,
    Retained(CFRetained<AXUIWrapper>),
    /// Enumerated, and the window published no chrome object. Final: an
    /// application that has never shown a tab bar for this window has none to
    /// start showing later.
    Absent,
    /// The application destroyed the object this window was controlled through
    /// (its tab bar went away, or the chrome moved to another AX root). Not
    /// final: the replacement is a *different* object, and the hash of the dead
    /// one never names it again — measured on Ghostty 2026-09-19, where
    /// collapsing to one tab and adding one back produced an `AXTabGroup` whose
    /// hash had never been seen before.
    Lost,
}

impl RetainedAnchor {
    /// Whether the next read enumerates this window's children again.
    ///
    /// `Absent` is a window that never published an object, so enumerating it
    /// again cannot find one — that is what keeps a window with no tab bar from
    /// paying a synchronous AX read on every commit attempt. `Lost` is the state
    /// that must keep asking, because its replacement is a new object.
    fn should_enumerate(&self) -> bool {
        matches!(self, RetainedAnchor::Unenumerated | RetainedAnchor::Lost)
    }

    /// The state to store when an enumeration found no chrome object.
    ///
    /// Only a window that *had* one keeps re-asking, because its replacement is
    /// a **different** object: the dead anchor's hash never names it again
    /// (measured on Ghostty 2026-09-19). Latching `Absent` there left the anchor
    /// unreachable when the tab bar came back.
    ///
    /// `readable` separates "the window published nothing" from "the read
    /// failed". A failure says nothing about the object, so it parks the window
    /// instead of re-paying a failing synchronous AX read on every commit
    /// attempt (Telegram 12.8 always fails `AXChildren`).
    fn without_anchor(&self, readable: bool) -> RetainedAnchor {
        match (readable, self) {
            (true, RetainedAnchor::Lost) => RetainedAnchor::Lost,
            _ => RetainedAnchor::Absent,
        }
    }

    /// Which variant this is, for tests. `CFRetained` is not comparable, so
    /// equality is decided on the state alone.
    #[cfg(test)]
    fn state(&self) -> &'static str {
        match self {
            RetainedAnchor::Unenumerated => "unenumerated",
            RetainedAnchor::Retained(_) => "retained",
            RetainedAnchor::Absent => "absent",
            RetainedAnchor::Lost => "lost",
        }
    }
}

#[derive(Debug)]
pub struct WindowOS {
    default_floating: bool,
    /// System chrome seen when the candidate was admitted (see
    /// [`window_policy::system_chrome`]).
    system_chrome: Option<bool>,
    id: WinID,
    ax_element: CFRetained<AXUIWrapper>,
    frame: IRect,
    padding: WindowPadding,
    pid: OnceLock<Pid>,
    /// The application this window belongs to, for the census label. The window's
    /// own element has no bundle id, and the caller already knows it.
    app_bundle: Option<String>,
    app_reference: OnceLock<Option<CFRetained<AXUIWrapper>>>,
    retained_anchor: RwLock<RetainedAnchor>,

    /// The last title read off the element, cached because reading one is a
    /// synchronous cross-process call and many callers want it for every
    /// window at once.
    ///
    /// An `RwLock` rather than a `OnceLock` like its neighbours: a title can
    /// change, and [`Self::invalidate_title`] clears it when the app reports
    /// `kAXTitleChangedNotification`. Missing that notification is the one
    /// way this can go stale.
    title: RwLock<Option<String>>,

    /// Whether a geometry write is in flight, so a frame read taken now is a
    /// readback rather than an observation of a settled window.
    readback_in_flight: bool,
}

#[derive(Default)]
pub(super) struct WindowEvidence {
    pub role: Option<String>,
    pub subrole: Option<String>,
    pub title: Option<String>,
    pub parent: Parent,
    pub fallback: window_policy::FallbackEvidence,
    pub position_valid: Option<bool>,
}

impl WindowEvidence {
    /// Whether the extra evidence of the fallback path — geometry and the
    /// on-screen surface — is what this candidate's decision is waiting for.
    ///
    /// The role is deliberately not part of the condition: it is evidence, not
    /// a gate, so a window whose application misreports its role can still be
    /// asked for the evidence that decides it.
    pub(super) fn needs_fallback(&self, config: &Config, bundle_id: Option<&str>) -> bool {
        self.subrole.is_some()
            && self.parent == Parent::Application
            && self.admission(config, bundle_id) == Admission::Defer
    }
    pub(super) fn admission(&self, config: &Config, bundle_id: Option<&str>) -> Admission {
        let rules = config.match_window_rules(
            self.title.as_deref(),
            Some(bundle_id.unwrap_or_default()),
            self.role.as_deref(),
            self.subrole.as_deref(),
        );
        // An unsupported AXParent is not proof of an attached child window.
        if rules.pending {
            Admission::Defer
        } else {
            window_policy::admission_with_fallback(
                self.role.as_deref(),
                self.subrole.as_deref(),
                self.parent,
                rules.track,
                self.fallback,
            )
        }
    }
}

/// What a parent element's window number and role together say about an
/// element.
///
/// The window number decides first because it is the only signal that survives
/// an application misreporting its frame's role: a parent that resolves to the
/// same window as the element is part of that window, whatever it is called.
/// Otherwise the parent's role answers whether this is a top-level element:
/// another window, sheet or drawer means chrome.
fn classify_parent(
    own_id: WinID,
    parent_window_id: Option<WinID>,
    parent_role: Option<&str>,
) -> Parent {
    if parent_window_id == Some(own_id) {
        return Parent::Attached;
    }
    match parent_role {
        Some("AXWindow" | "AXSheet" | "AXDrawer") => Parent::Attached,
        Some("AXApplication") => Parent::Application,
        Some(_) => Parent::Other,
        None => Parent::Unknown,
    }
}

impl WindowOS {
    /// The largest single-coordinate difference between two frames, in points.
    /// Compares each edge rather than the origin, because an AX read may report
    /// a size change as a moved origin without the window having moved.
    fn frame_delta(left: IRect, right: IRect) -> i32 {
        [
            left.min.x - right.min.x,
            left.min.y - right.min.y,
            left.max.x - right.max.x,
            left.max.y - right.max.y,
        ]
        .into_iter()
        .map(i32::abs)
        .max()
        .unwrap_or(0)
    }

    /// Whether a failed [`SLSGetWindowBounds`] answered "no window carries this
    /// id".
    ///
    /// The window server stores the sentinel `(inf, inf, 0, 0)` when it fails to
    /// find the window and leaves the rectangle untouched when it never got that
    /// far. The sentinel is therefore the only thing separating "the window is
    /// gone" from "the read did not happen", and the census keeps the two apart:
    /// the first is an answer, the second is a gap in the evidence.
    fn native_rect_was_absent(rect: CGRect) -> bool {
        !rect.origin.x.is_finite() || !rect.origin.y.is_finite()
    }

    /// Reads this window's outer frame from the window server and counts the
    /// outcome under `source=skylight`.
    ///
    /// The result is deliberately not consumed: AX stays the frame this window
    /// reports, and this read exists to give the census a second, application
    /// independent rate to compare it against. It answers for windows AX cannot
    /// frame at all, so a failure here is the window server declining, not an
    /// application being slow.
    fn observe_native_frame(&self) -> Result<IRect> {
        let mut rect = CGRect::default();
        let status = unsafe { SLSGetWindowBounds(SLSMainConnectionID(), self.id, &mut rect) };
        if status == CGError::Success {
            super::ax_census::skylight_read(
                &self.census_context(),
                "SLSGetWindowBounds",
                super::ax_census::Kind::Success,
            );
            return Ok(irect_from(rect));
        }
        let kind = if status == CGError::Failure && Self::native_rect_was_absent(rect) {
            super::ax_census::Kind::Absent
        } else {
            super::ax_census::Kind::Failure
        };
        super::ax_census::skylight_read(&self.census_context(), "SLSGetWindowBounds", kind);
        Err(Error::invalid_window(&format!(
            "window server has no frame for window {} (status {})",
            self.id, status.0
        )))
    }

    /// Reads one AX frame attribute, counting an unusable answer against the
    /// window-server frame read that already ran for this window.
    fn ax_frame_attribute(
        &self,
        attribute: &'static str,
        native: &Result<IRect>,
    ) -> Result<CFRetained<AXUIWrapper>> {
        let name = CFString::from_static_str(attribute);
        self.ax_element
            .get_attribute::<AXUIWrapper>(&name)
            .inspect_err(|_| self.census_frame_comparison(native, None))
    }

    /// Counts one AX frame read against its window-server sibling, so the
    /// summary can state how often the two sources disagree and by how much.
    ///
    /// `ax` is `None` when AX produced no frame. Neither outcome is a failure:
    /// two reads that both succeeded and disagree is exactly the measurement.
    fn census_frame_comparison(&self, native: &Result<IRect>, ax: Option<IRect>) {
        let subject = match (ax, native) {
            (None, _) => super::ax_census::FRAME_AX_UNAVAILABLE,
            (Some(_), Err(_)) => super::ax_census::FRAME_NATIVE_UNAVAILABLE,
            (Some(ax), Ok(native)) => {
                super::ax_census::frame_delta_subject(Self::frame_delta(ax, *native))
            }
        };
        super::ax_census::skylight_compare(
            &self.census_context(),
            subject,
            self.readback_in_flight,
        );
    }

    /// Who this window is, for the accessibility census. The bundle id is filled
    /// in where the caller knows the application; the window number and the pid
    /// are always known here.
    pub(in crate::manager) fn census_context(&self) -> super::ax_census::Context<'_> {
        super::ax_census::Context {
            window: Some(self.id),
            pid: self.pid.get().copied(),
            bundle_id: self.app_bundle.as_deref(),
        }
    }

    /// Tells this window which application owns it, before any evidence is read:
    /// without it every window-level census row is labelled with an unknown
    /// application, which is the one column a per-application question needs.
    pub(super) fn set_census_application(&mut self, pid: Option<Pid>, bundle_id: Option<&str>) {
        // Only a caller that knows the owning application seeds the pid; the
        // lazy element read stays the fallback for everyone else.
        if let Some(pid) = pid {
            let _ = self.pid.set(pid);
        }
        self.app_bundle = bundle_id.map(str::to_owned);
    }

    /// Creates a new `Window` instance using an empty configuration.
    /// Non-standard windows require an explicit rule or independent-window evidence.
    ///
    /// # Arguments
    ///
    /// * `element` - A `CFRetained<AXUIWrapper>` reference to the Accessibility UI element.
    ///
    /// # Returns
    ///
    /// `Ok(Window)` if the window is created successfully, otherwise `Err(Error)`.
    #[instrument(level = Level::TRACE, ret)]
    pub fn new(element: &CFRetained<AXUIWrapper>) -> Result<Self> {
        // The caller here is a test or a one-off probe: it owns no application
        // context, so the census labels the window with an unknown one.
        Self::new_with_config(element, &Config::default(), None, None)
    }

    /// Creates a new `Window` instance.
    ///
    /// # Arguments
    ///
    /// * `element` - A `CFRetained<AXUIWrapper>` reference to the Accessibility UI element.
    /// * `config` - The current Spool configuration, used to evaluate window rules.
    /// * `bundle_id` - The bundle identifier of the owning application, if known.
    ///
    /// # Returns
    ///
    /// `Ok(Window)` if the window is created successfully, otherwise `Err(Error)`.
    #[instrument(level = Level::TRACE, ret)]
    pub fn new_with_config(
        element: &CFRetained<AXUIWrapper>,
        config: &Config,
        bundle_id: Option<&str>,
        owner_pid: Option<Pid>,
    ) -> Result<Self> {
        let context = super::ax_census::Context {
            window: None,
            pid: owner_pid,
            bundle_id,
        };
        // The first call that can drop a candidate: without a window number there
        // is nothing to admit, and that fact was invisible until it was counted.
        let id = super::ax_census::ax_read(&context, "AXWindowId", ax_window_id(element.as_ptr()))?;
        let mut window = Self::from_element(id, element);
        // Labelled before the first read, so a census row names the application.
        window.set_census_application(owner_pid, bundle_id);
        let mut evidence = WindowEvidence {
            role: window.role().ok(),
            subrole: window.subrole().ok(),
            title: window.title().ok(),
            parent: window.parent(),
            ..Default::default()
        };
        // Window chrome and movable/resizable are read for every candidate: the
        // policy needs them to tell a window from a system surface, not only when
        // a subrole is unknown. Geometry and the on-screen surface stay
        // fallback-only, where they are the whole evidence.
        for step in [2, 3, 5, 6] {
            window.read_fallback_step(&mut evidence, step);
        }
        if evidence.needs_fallback(config, bundle_id) {
            for step in [0, 1, 4] {
                window.read_fallback_step(&mut evidence, step);
            }
        }
        window.admit(evidence, config, bundle_id)
    }

    /// Construction without AX reads; discovery gathers evidence across ticks.
    pub(super) fn from_element(id: WinID, element: &CFRetained<AXUIWrapper>) -> Self {
        Self {
            default_floating: false,
            system_chrome: None,
            id,
            ax_element: element.clone(),
            frame: IRect::default(),
            padding: WindowPadding::NONE,
            pid: OnceLock::new(),
            app_bundle: None,
            app_reference: OnceLock::new(),
            retained_anchor: RwLock::new(RetainedAnchor::Unenumerated),
            title: RwLock::new(None),
            readback_in_flight: false,
        }
    }

    /// The parent element, counted: this read belongs to the window's evidence
    /// and stayed invisible to the census until it was labelled here.
    pub(super) fn parent_element(&self) -> Result<CFRetained<AXUIWrapper>> {
        super::ax_census::ax_read(
            &self.census_context(),
            "AXParent",
            self.ax_element
                .get_attribute(&CFString::from_static_str(kAXParentAttribute)),
        )
    }

    /// What this window's parent says about it.
    ///
    /// Two facts, and the window number comes first: an application that
    /// misreports its frame's role also misreports what its children call their
    /// parent, so the role string alone misses exactly those applications (Emacs
    /// 30 answers `AXTextField` for both).
    pub(super) fn parent(&self) -> Parent {
        let Ok(parent) = self.parent_element() else {
            return Parent::Unknown;
        };
        self.classify_parent_of(&parent)
    }

    /// The classification for a parent element the caller already holds: staged
    /// discovery reads the parent in its own step and must not read it twice.
    pub(super) fn classify_parent_of(&self, parent: &CFRetained<AXUIWrapper>) -> Parent {
        let window_id = super::ax_census::ax_read(
            &self.census_context(),
            "AXParentWindowId",
            ax_window_id(parent.as_ptr()),
        )
        .ok();
        let role =
            super::ax_census::ax_read(&self.census_context(), "AXParentRole", parent.role()).ok();
        classify_parent(self.id, window_id, role.as_deref())
    }

    /// Each stage issues at most one cross-process AX read.
    pub(super) fn read_fallback_step(&self, evidence: &mut WindowEvidence, step: u8) {
        match step {
            0 => {
                evidence.position_valid = super::ax_census::ax_read(
                    &self.census_context(),
                    "AXPosition",
                    self.ax_element
                        .get_attribute::<AXUIWrapper>(&CFString::from_static_str(
                            kAXPositionAttribute,
                        )),
                )
                .ok()
                .and_then(|value| {
                    let mut point = CGPoint::default();
                    unsafe {
                        AXValueGetValue(
                            value.as_ptr(),
                            kAXValueTypeCGPoint,
                            NonNull::from(&mut point).as_ptr().cast(),
                        )
                    }
                    .then_some(point.x.is_finite() && point.y.is_finite())
                });
            }
            1 => {
                let size_valid = super::ax_census::ax_read(
                    &self.census_context(),
                    "AXSize",
                    self.ax_element
                        .get_attribute::<AXUIWrapper>(&CFString::from_static_str(kAXSizeAttribute)),
                )
                .ok()
                .and_then(|value| {
                    let mut size = CGSize::default();
                    unsafe {
                        AXValueGetValue(
                            value.as_ptr(),
                            kAXValueTypeCGSize,
                            NonNull::from(&mut size).as_ptr().cast(),
                        )
                    }
                    .then_some(
                        size.width.is_finite()
                            && size.height.is_finite()
                            && size.width > 0.0
                            && size.height > 0.0,
                    )
                });
                evidence.fallback.geometry = evidence
                    .position_valid
                    .zip(size_valid)
                    .map(|(position, size)| position && size);
            }
            2 => {
                evidence.fallback.close_button = self.read_button(kAXCloseButtonAttribute);
            }
            3 => {
                evidence.fallback.minimize_button = self.read_button(kAXMinimizeButtonAttribute);
            }
            5 => {
                evidence.fallback.movable = self.is_movable().ok();
            }
            6 => {
                evidence.fallback.resizable = self.is_resizable().ok();
            }
            _ => {
                let options = CGWindowListOption::OptionOnScreenOnly
                    | CGWindowListOption::ExcludeDesktopElements;
                let info = CGWindowListCopyWindowInfo(options, kCGNullWindowID);
                if info.is_none() {
                    super::ax_census::cg(
                        "CGWindowListCopyWindowInfo",
                        super::ax_census::Kind::Failure,
                        &self.census_context(),
                    );
                }
                evidence.fallback.surface = info.map(|info| {
                    let array =
                        unsafe { info.cast_unchecked::<CFDictionary<CFString, CFNumber>>() };
                    array.iter().any(|description| {
                        super::interactive_owner_from_description(&description, true)
                            .is_some_and(|(id, _)| id == self.id)
                    })
                });
            }
        }
    }

    /// Whether one chrome button exists on this window: `Some(true)` when AX
    /// answers with an element, `Some(false)` when it says there is none, and
    /// `None` when the read itself failed. The three are different facts.
    fn read_button(&self, attribute: &'static str) -> Option<bool> {
        match super::ax_census::ax_read(
            &self.census_context(),
            attribute,
            self.ax_element
                .get_attribute::<AXUIWrapper>(&CFString::from_static_str(attribute)),
        ) {
            Ok(_) => Some(true),
            Err(error)
                if error.macos_code() == Some(kAXErrorNoValue)
                    || error.macos_code() == Some(kAXErrorAttributeUnsupported) =>
            {
                Some(false)
            }
            Err(_) => None,
        }
    }

    /// Records the placement the admission decision handed over. Layout is a
    /// separate decision: this is only the preference the window starts from.
    pub(super) fn set_initial_placement(&mut self, placement: InitialPlacement) {
        self.default_floating = placement == InitialPlacement::Floating;
    }

    /// Pure admission shared by `AXWindows` inventory and staged discovery.
    pub(super) fn admit(
        mut self,
        evidence: WindowEvidence,
        config: &Config,
        bundle_id: Option<&str>,
    ) -> Result<Self> {
        let decision = evidence.admission(config, bundle_id);
        self.system_chrome = window_policy::system_chrome(
            evidence.fallback.close_button,
            evidence.fallback.minimize_button,
        );
        debug!(window_id = self.id, ?decision, fallback = ?evidence.fallback,
            "window admission");
        // The admission outcome is a fact about a candidate, not a call result: it
        // is what distinguishes "this application is not read" from "its windows
        // are read and refused", which look identical from the outside.
        super::ax_census::record(
            super::ax_census::Source::Ax,
            "admit",
            match decision {
                Admission::Track(InitialPlacement::Tiled) => "track",
                Admission::Track(InitialPlacement::Floating) => "track_floating",
                Admission::Ignore => "ignore",
                Admission::Defer => "defer",
            },
            super::ax_census::Kind::Success,
            &self.census_context(),
        );
        let WindowEvidence {
            role,
            subrole,
            title,
            ..
        } = evidence;
        let Admission::Track(placement) = decision else {
            return Err(Error::invalid_window(&format!(
                "Window admission {decision:?}, id: {}, role {role:?}, subrole {subrole:?}",
                self.id()
            )));
        };
        self.set_initial_placement(placement);

        trace!(
            "created {} title: {} role: {} subrole: {}",
            self.id(),
            title.unwrap_or_default(),
            role.unwrap_or_default(),
            subrole.unwrap_or_default(),
        );
        Ok(self)
    }

    fn attribute_is_settable(&self, attribute: &'static str) -> Result<bool> {
        let mut settable = 0;
        let attribute = CFString::from_static_str(attribute);
        let status = unsafe {
            AXUIElementIsAttributeSettable(
                self.ax_element.as_ptr(),
                CFRetained::as_ptr(&attribute).as_ptr().cast(),
                &raw mut settable,
            )
        };
        if status == kAXErrorAttributeUnsupported {
            return Ok(false);
        }
        status.to_result(function_name!())?;
        Ok(settable != 0)
    }

    fn app_reference(&self) -> Option<CFRetained<AXUIWrapper>> {
        self.app_reference
            .get_or_init(|| {
                self.pid()
                    .map(|pid| unsafe { AXUIElementCreateApplication(pid) })
                    .and_then(AXUIWrapper::from_retained)
                    .inspect_err(|err| warn!("error getting app reference: {err}"))
                    .ok()
            })
            .clone()
    }

    /// Disables `AXEnhancedUserInterface` on this window's app if it is currently enabled.
    ///
    /// The returned lease must be passed to [`Self::reenable_enhanced_ui`]. The
    /// first AX probe/write and ref-count acquisition happen under one lock, so
    /// concurrent windows cannot race through two independent first-acquire paths.
    fn disable_enhanced_ui(&self) -> Option<EnhancedUiLease> {
        let pid = self.pid().ok()?;
        let application = self.app_reference()?;
        let key = EnhancedUiKey::new(pid, ax_window_incarnation(&application));
        let attr = CFString::from_static_str("AXEnhancedUserInterface");

        acquire_enhanced_ui_state(&ENHANCED_UI_STATES, key, || {
            let enabled = application
                .get_attribute::<CFBoolean>(&attr)
                .is_ok_and(|value| CFBoolean::value(&value));
            if !enabled {
                return false;
            }

            let result = unsafe {
                AXUIElementSetAttributeValue(
                    application.as_ptr(),
                    attr.as_ref(),
                    kCFBooleanFalse.unwrap(),
                )
            }
            .to_result("disable AXEnhancedUserInterface");
            if let Err(error) = result {
                warn!(%error, "unable to disable AXEnhancedUserInterface");
                return false;
            }
            true
        });

        Some(EnhancedUiLease { key, application })
    }

    /// Releases an `AXEnhancedUserInterface` lease and restores the attribute
    /// after the final concurrent operation on this exact application object.
    fn reenable_enhanced_ui(lease: Option<EnhancedUiLease>) {
        let Some(lease) = lease else { return };
        release_enhanced_ui_state(&ENHANCED_UI_STATES, lease.key, || {
            let attr = CFString::from_static_str("AXEnhancedUserInterface");
            let result = unsafe {
                AXUIElementSetAttributeValue(
                    lease.application.as_ptr(),
                    attr.as_ref(),
                    kCFBooleanTrue.unwrap(),
                )
            }
            .to_result("reenable AXEnhancedUserInterface");
            if let Err(error) = result {
                warn!(%error, "unable to reenable AXEnhancedUserInterface");
            }
        });
    }

    fn set_ax_position(&mut self, origin: Origin) -> Result<()> {
        let native = native_origin(origin, self.padding);
        let mut point = CGPoint::new(f64::from(native.x), f64::from(native.y));
        let position_ref = unsafe {
            AXValueCreate(
                kAXValueTypeCGPoint,
                NonNull::from(&mut point).as_ptr().cast(),
            )
        };
        let position = AXUIWrapper::from_retained(position_ref)?;
        super::ax_census::ax_write(
            &self.census_context(),
            "AXPosition",
            unsafe {
                AXUIElementSetAttributeValue(
                    self.ax_element.as_ptr(),
                    CFString::from_static_str(kAXPositionAttribute).as_ref(),
                    position.as_ref(),
                )
            }
            .to_result(function_name!()),
        )?;

        let size = self.frame.size();
        self.frame.min = origin;
        self.frame.max = origin + size;
        Ok(())
    }

    fn set_ax_size(&mut self, size: Size) -> Result<()> {
        let native = native_size(size, self.padding);
        let mut cgsize = CGSize::new(f64::from(native.x), f64::from(native.y));
        let size_ref = unsafe {
            AXValueCreate(
                kAXValueTypeCGSize,
                NonNull::from(&mut cgsize).as_ptr().cast(),
            )
        };
        let size_value = AXUIWrapper::from_retained(size_ref)?;
        super::ax_census::ax_write(
            &self.census_context(),
            "AXSize",
            unsafe {
                AXUIElementSetAttributeValue(
                    self.ax_element.as_ptr(),
                    CFString::from_static_str(kAXSizeAttribute).as_ref(),
                    size_value.as_ref(),
                )
            }
            .to_result(function_name!()),
        )?;

        self.frame.max = self.frame.min + size;
        Ok(())
    }

    /// Writes a complete target frame without trusting the cached frame to
    /// decide whether any AX call can be skipped.
    fn write_ax_frame(&mut self, target_frame: IRect, previous_frame: IRect) -> Result<()> {
        let size = target_frame.size();
        self.set_ax_size(size)?;

        let mut previous_observed_frame = previous_frame;
        let mut staged = false;
        for attempt in 1..=3 {
            let Ok(actual_frame) = self.update_frame() else {
                break;
            };
            let Some(staging_origin) =
                resize_staging_origin(previous_observed_frame, actual_frame, size.x)
            else {
                break;
            };
            debug!(
                attempt,
                requested_width = size.x,
                actual_width = actual_frame.width(),
                staging_x = staging_origin.x,
                "retrying partially constrained AX resize from an offscreen origin"
            );
            staged = true;
            previous_observed_frame = actual_frame;
            self.set_ax_position(staging_origin)?;
            self.set_ax_size(size)?;
        }

        if staged && let Ok(final_frame) = self.update_frame() {
            debug!(
                requested_width = size.x,
                actual_width = final_frame.width(),
                "completed staged AX resize"
            );
        }

        // AX commonly moves a window while changing its size. Reassert the
        // intended origin between two size writes, matching the sequence used
        // by mature macOS window managers.
        self.set_ax_position(target_frame.min)?;
        self.set_ax_size(size)
    }

    /// Always refreshes the frame cache after a geometry request. AX setters
    /// are not transactional, so a failed sequence may still have moved or
    /// resized the window. The original write error still reaches the caller,
    /// while the readback keeps subsequent geometry decisions synchronized.
    fn observe_geometry_write(
        &mut self,
        operation: &'static str,
        write_result: Result<()>,
    ) -> Result<IRect> {
        observe_geometry_write_result(operation, write_result, || self.update_frame())
    }

    /// Makes the window the key window for its application by sending synthesized events.
    ///
    /// # Arguments
    ///
    /// * `psn` - The process serial number of the application.
    fn make_key_window(&self, psn: &ProcessSerialNumber) -> Result<()> {
        // Reason: On macOS 14 (Sonoma), CGSEncodeEventRecord serializes the raw event
        // buffer via NSKeyedArchiver, misinterpreting 0xFF fill as an ObjC class pointer,
        // causing SIGABRT. See https://github.com/karinushka/paneru/issues/123
        if macos_major_version() == 14 {
            debug!("make_key_window: skipped on macOS 14 (Sonoma) to prevent crash");
            return Ok(());
        }
        let window_id = self.id();
        let mut event_bytes = [0u8; 0xf8];
        event_bytes[0x04] = 0xf8;
        event_bytes[0x3a] = 0x10;
        event_bytes[0x3c..0x40].copy_from_slice(&window_id.to_ne_bytes());
        event_bytes[0x20..0x30].fill(0xff);

        event_bytes[0x08] = 0x01;
        unsafe { SLPSPostEventRecordTo(psn, event_bytes.as_ptr().cast()) }
            .to_result(function_name!())?;

        event_bytes[0x08] = 0x02;
        unsafe { SLPSPostEventRecordTo(psn, event_bytes.as_ptr().cast()) }
            .to_result(function_name!())?;
        Ok(())
    }

    fn represented_window_id(&self) -> Result<WinID> {
        let Some(anchor) = self.retained_anchor()? else {
            return Ok(self.id);
        };
        // Retain the chrome object, not a hash or a list of application tabs.
        // AppKit reparents this object when the independently visible AX root changes.
        let root = match anchor.get_attribute::<AXUIWrapper>(&CFString::from_static_str("AXWindow"))
        {
            Ok(root) => root,
            Err(error) if retained_chrome_is_gone(&error) => {
                // The application destroyed the object it handed us (Finder hides
                // the tab bar when one tab is left). The window itself is the
                // control target now, and the object may come back; parking the
                // commit instead leaves the window unmovable for the rest of the
                // session.
                warn!(
                    window_id = self.id,
                    "retained chrome object is gone; treating the window as its own control target"
                );
                self.invalidate_retained_anchor();
                return Ok(self.id);
            }
            Err(error) => return Err(error),
        };
        let mut pid = 0;
        unsafe { accessibility_sys::AXUIElementGetPid(root.as_ptr(), &raw mut pid) }
            .to_result(function_name!())?;
        if pid != self.pid()? || root.role()? != "AXWindow" {
            return Err(Error::InvalidWindow);
        }
        ax_window_id(root.as_ptr())
    }

    /// This window's direct children, each paired with its accessibility role.
    ///
    /// One read: [`Self::represented_window_id`] picks the retained anchor
    /// out of these handles, so the child list is never enumerated twice.
    fn children_with_roles(&self) -> Result<Vec<(String, CFRetained<AXUIWrapper>)>> {
        let children = self
            .ax_element
            .get_attribute::<CFArray<AXUIWrapper>>(&CFString::from_static_str("AXChildren"))?;
        children
            .to_vec()
            .into_iter()
            .map(|child| child.role().map(|role| (role, child)))
            .collect()
    }

    /// The retained chrome object, enumerating this window's children once when
    /// nothing has been resolved yet. `Err` only for an ambiguous child list.
    fn retained_anchor(&self) -> Result<Option<CFRetained<AXUIWrapper>>> {
        {
            let anchor = self.retained_anchor.force_read();
            if !anchor.should_enumerate() {
                return match &*anchor {
                    RetainedAnchor::Retained(anchor) => Ok(Some(anchor.clone())),
                    _ => Ok(None),
                };
            }
        }
        let children = self.children_with_roles();
        let readable = children.is_ok();
        if let Err(error) = children.as_ref() {
            // Failing to enumerate this window's children is not evidence
            // that another window owns this element. Some applications
            // advertise `AXChildren` and then always fail the read
            // (Telegram 12.8 answers `kAXErrorFailure` in about a
            // millisecond), and treating that as an unknown control target
            // suspends every geometry commit for the window indefinitely.

            warn!(
                window_id = self.id,
                %error,
                "window child list unreadable; treating the element as its own control target"
            );
        }
        let anchor = direct_presentation_anchor(children)?;
        // Decide and store under ONE guard: a concurrent reader may have
        // resolved an object while this enumeration was in flight, and its
        // answer is at least as fresh as this one.
        let mut state = self.retained_anchor.force_write();
        match (anchor, &*state) {
            (Some(anchor), _) => {
                *state = RetainedAnchor::Retained(anchor.clone());
                Ok(Some(anchor))
            }
            (None, RetainedAnchor::Retained(anchor)) => Ok(Some(anchor.clone())),
            (None, current) => {
                let next = current.without_anchor(readable);
                *state = next;
                Ok(None)
            }
        }
    }

    /// Records that the retained chrome object was destroyed.
    ///
    /// `Lost` rather than `Unenumerated`: both re-enumerate, but they differ on
    /// what an empty enumeration afterwards means. `Unenumerated` resolves to
    /// `Absent` and parks the window forever; `Lost` keeps asking, which is what
    /// lets the window adopt the replacement object. Callers only reach this
    /// with a resolved object in hand, so the window did have an anchor.
    fn invalidate_retained_anchor(&self) {
        *self.retained_anchor.force_write() = RetainedAnchor::Lost;
    }
}

impl WindowApi for WindowOS {
    fn default_floating(&self) -> bool {
        self.default_floating
    }

    /// Returns the ID of the window.
    ///
    /// # Returns
    ///
    /// The window ID as `WinID`.
    fn id(&self) -> WinID {
        self.id
    }

    fn incarnation(&self) -> WindowIncarnation {
        ax_window_incarnation(&self.ax_element)
    }

    fn is_presenting(&self) -> Result<bool> {
        self.represented_window_id().map(|target| target == self.id)
    }

    /// Returns the current frame (`CGRect`) of the window.
    ///
    /// # Returns
    ///
    /// The window's frame as `CGRect`.
    fn cached_frame(&self) -> IRect {
        self.frame
    }

    /// Returns the accessibility element of the window.
    ///
    /// # Returns
    ///
    /// A `CFRetained<AXUIWrapper>` representing the accessibility element.
    fn element(&self) -> Option<CFRetained<AXUIWrapper>> {
        Some(self.ax_element.clone())
    }

    /// Retrieves the title of the window.
    ///
    /// # Returns
    ///
    /// `Ok(String)` with the window title if successful, otherwise `Err(Error)`.
    fn title(&self) -> Result<String> {
        if let Some(cached) = self.title.force_read().clone() {
            return Ok(cached);
        }
        let title = super::ax_census::ax_read(
            &self.census_context(),
            "AXTitle",
            known_window_title(self.ax_element.title()),
        )?;
        *self.title.force_write() = Some(title.clone());
        Ok(title)
    }

    fn invalidate_title(&self) {
        self.title.force_write().take();
    }

    fn retained_title(&self) -> Option<String> {
        self.title.force_read().clone()
    }

    /// Returns true if the window has a child role.
    fn child_role(&self) -> Result<bool> {
        let role = self.role()?;
        Ok(["AXSheet", "AXDrawer"]
            .iter()
            .any(|axrole| axrole.eq(&role)))
    }

    /// Retrieves the role of the window (e.g., "`AXWindow`").
    ///
    /// # Returns
    ///
    /// `Ok(String)` with the window role if successful, otherwise `Err(Error)`.
    fn role(&self) -> Result<String> {
        super::ax_census::ax_read(&self.census_context(), "AXRole", self.ax_element.role())
    }

    /// Retrieves the subrole of the window (e.g., "`AXStandardWindow`").
    ///
    /// # Returns
    ///
    /// `Ok(String)` with the window subrole if successful, otherwise `Err(Error)`.
    fn subrole(&self) -> Result<String> {
        super::ax_census::ax_read(
            &self.census_context(),
            "AXSubrole",
            self.ax_element.subrole(),
        )
    }

    #[instrument(level = Level::DEBUG, ret)]
    fn is_minimized(&self) -> bool {
        self.ax_element.minimized().is_ok_and(|minimized| minimized)
    }

    fn try_is_full_screen(&self) -> Result<bool> {
        super::ax_census::ax_read(
            &self.census_context(),
            "AXFullScreen",
            self.ax_element.full_screen(),
        )
    }

    fn system_chrome(&self) -> Option<bool> {
        self.system_chrome
    }

    fn is_movable(&self) -> Result<bool> {
        super::ax_census::ax_settable(
            &self.census_context(),
            "AXPosition.settable",
            self.attribute_is_settable(kAXPositionAttribute),
        )
    }

    fn is_resizable(&self) -> Result<bool> {
        super::ax_census::ax_settable(
            &self.census_context(),
            "AXSize.settable",
            self.attribute_is_settable(kAXSizeAttribute),
        )
    }

    #[instrument(level = Level::TRACE)]
    fn reposition(&mut self, origin: Origin) -> Result<IRect> {
        let enhanced_ui_lease = self.disable_enhanced_ui();
        // Any frame read in here is reading back a write, not observing a
        // settled window: the census separates the two, because a disagreement
        // between AX and the window server means something different in each.
        self.readback_in_flight = true;
        let write_result = self.set_ax_position(origin);
        let result = self.observe_geometry_write("reposition", write_result);
        self.readback_in_flight = false;
        Self::reenable_enhanced_ui(enhanced_ui_lease);
        result
    }

    #[instrument(level = Level::TRACE)]
    fn resize_preserving_origin(&mut self, target: IRect) -> Result<IRect> {
        let enhanced_ui_lease = self.disable_enhanced_ui();
        self.readback_in_flight = true;
        let write_result = self.set_ax_size(target.size());
        let mut result = self.observe_geometry_write("resize_preserving_origin", write_result);

        if result
            .as_ref()
            .is_ok_and(|observed| observed.min != target.min)
        {
            let write_result = self.set_ax_position(target.min);
            result = self.observe_geometry_write("restore_resize_origin", write_result);
        }

        self.readback_in_flight = false;
        Self::reenable_enhanced_ui(enhanced_ui_lease);
        result
    }

    #[instrument(level = Level::TRACE)]
    fn set_frame(&mut self, frame: IRect) -> Result<IRect> {
        let previous_frame = self.frame;
        let enhanced_ui_lease = self.disable_enhanced_ui();
        self.readback_in_flight = true;
        let write_result = self.write_ax_frame(frame, previous_frame);
        let result = self.observe_geometry_write("set_frame", write_result);
        self.readback_in_flight = false;
        Self::reenable_enhanced_ui(enhanced_ui_lease);
        result
    }

    /// Updates the internal `frame` of the window by querying its current position and size from the Accessibility API.
    /// It also updates the `width_ratio`.
    ///
    /// # Arguments
    ///
    /// * `display_bounds` - An optional `CGRect` representing the bounds of the display the window is on.
    ///
    /// # Returns
    ///
    /// `Ok(())` if the frame is updated successfully, otherwise `Err(Error)`.
    fn update_frame(&mut self) -> Result<IRect> {
        // The window-server read runs first and unconditionally: it is a local
        // call that no application can block, so it is the one frame still
        // available when AX has none. Its value is counted, not consumed.
        let native = self.observe_native_frame();

        let position = self.ax_frame_attribute(kAXPositionAttribute, &native)?;
        let size = self.ax_frame_attribute(kAXSizeAttribute, &native)?;

        let mut frame = CGRect::default();
        let (position_ok, size_ok) = unsafe {
            let position_ok = AXValueGetValue(
                position.as_ptr(),
                kAXValueTypeCGPoint,
                NonNull::from(&mut frame.origin).as_ptr().cast(),
            );
            let size_ok = AXValueGetValue(
                size.as_ptr(),
                kAXValueTypeCGSize,
                NonNull::from(&mut frame.size).as_ptr().cast(),
            );
            (position_ok, size_ok)
        };
        if !position_ok || !size_ok {
            self.census_frame_comparison(&native, None);
            return Err(Error::invalid_window(&format!(
                "unable to decode AX frame for window {} (position: {position_ok}, size: {size_ok})",
                self.id
            )));
        }
        let ax_frame = irect_from(frame);
        self.census_frame_comparison(&native, Some(ax_frame));
        // if (CGRectEqualToRect(new_frame, window->frame)) {
        //     debug("%s:DEBOUNCED %s %d\n", __FUNCTION__, window->application->name, window->id);
        // }
        self.frame = padded_frame(ax_frame, self.padding);

        Ok(self.frame)
    }

    /// Focuses the window without raising it. This involves sending specific events to the process.
    ///
    /// A request for the window that is already the focused window of the
    /// focused application is a no-op. Re-sending the private key-window events
    /// interrupts `AppKit` mouse tracking and can visibly reactivate the window
    /// during an ordinary click.
    ///
    /// # Arguments
    ///
    /// * `currently_focused` - A reference to the currently focused window.
    #[instrument(level = Level::DEBUG, skip(currently_focused))]
    fn focus_without_raise(
        &self,
        psn: ProcessSerialNumber,
        currently_focused: &Window,
        focused_psn: ProcessSerialNumber,
        delivery: FocusDelivery,
    ) -> Result<()> {
        let window_id = self.id();
        if !focus_without_raise_changes_focus(window_id, psn, currently_focused.id(), focused_psn) {
            trace!(window_id, "focus-without-raise already current");
            return Ok(());
        }
        debug!("{window_id}");
        if focused_psn == psn {
            let mut event_bytes = [0u8; 0xf8];
            event_bytes[0x04] = 0xf8;
            event_bytes[0x08] = 0x0d;

            event_bytes[0x8a] = 0x02;
            event_bytes[0x3c..0x40].copy_from_slice(&currently_focused.id().to_ne_bytes());
            unsafe {
                SLPSPostEventRecordTo(&focused_psn, event_bytes.as_ptr().cast())
                    .to_result(function_name!())?;
            }

            // Artificially delay the activation. This is necessary because some
            // applications appear to be confused if both of the events appear instantaneously.
            thread::sleep(Duration::from_millis(20));

            event_bytes[0x8a] = 0x01;
            event_bytes[0x3c..0x40].copy_from_slice(&window_id.to_ne_bytes());
            unsafe {
                SLPSPostEventRecordTo(&psn, event_bytes.as_ptr().cast())
                    .to_result(function_name!())?;
            }
        }

        unsafe {
            _SLPSSetFrontProcessWithOptions(&psn, window_id, CPS_USER_GENERATED)
                .to_result(function_name!())?;
        }
        if delivery.needs_synthesized_click() {
            self.make_key_window(&psn)
        } else {
            trace!(window_id, "the pointer press itself makes this window key");
            Ok(())
        }
    }

    /// Focuses the window and raises it to the front.
    #[instrument(level = Level::DEBUG)]
    fn focus_with_raise(&self, psn: ProcessSerialNumber, delivery: FocusDelivery) -> Result<()> {
        let window_id = self.id();
        unsafe {
            _SLPSSetFrontProcessWithOptions(&psn, window_id, CPS_USER_GENERATED)
                .to_result(function_name!())?;
        }
        if delivery.needs_synthesized_click() {
            self.make_key_window(&psn)?;
        } else {
            trace!(window_id, "the pointer press itself makes this window key");
        }
        let element_ref = self.ax_element.as_ptr();
        let action = CFString::from_static_str(kAXRaiseAction);
        unsafe { AXUIElementPerformAction(element_ref, &action) }.to_result(function_name!())
    }

    #[instrument(level = Level::DEBUG)]
    fn raise_to_front(&self) -> Result<()> {
        let connection = unsafe { SLSMainConnectionID() };
        unsafe { SLSOrderWindow(connection, self.id(), 1, 0) }.to_result(function_name!())
    }

    #[instrument(level = Level::DEBUG)]
    fn raise_without_focus(&self) {
        let element_ref = self.ax_element.as_ptr();
        let action = CFString::from_static_str(kAXRaiseAction);
        let _ = unsafe { AXUIElementPerformAction(element_ref, &action) }
            .to_result(function_name!())
            .inspect_err(|error| {
                warn!(window_id = self.id(), %error, "unable to raise window without focus");
            });
    }

    fn pid(&self) -> Result<Pid> {
        if let Some(pid) = self.pid.get().copied() {
            return Ok(pid);
        }

        let mut last_err = None;
        for _ in 0..2 {
            let mut pid: Pid = 0;
            let res = unsafe { AXUIElementGetPid(self.ax_element.as_ptr(), &raw mut pid) }
                .to_result(function_name!());

            match res {
                Ok(()) if pid != 0 => {
                    let _ = self.pid.set(pid);
                    return Ok(pid);
                }
                Ok(()) => {
                    last_err = Some(Error::InvalidInput(format!(
                        "can not get valid pid from {:?}.",
                        self.ax_element
                    )));
                }
                Err(err) => {
                    let code = err.macos_code();
                    last_err = Some(err);
                    if code != Some(accessibility_sys::kAXErrorCannotComplete) {
                        break;
                    }
                }
            }
        }

        Err(last_err.unwrap_or_else(|| Error::InvalidInput("unknown pid failure".into())))
    }

    fn set_padding(&mut self, padding: WindowPadding) {
        self.padding = padding;
    }

    fn padding(&self) -> WindowPadding {
        self.padding
    }
}

/// Whether an AX read failure means the retained chrome object no longer exists.
///
/// Measured 2026-09-18 and re-confirmed live 2026-09-19: reading the retained
/// `AXTabGroup` after the application destroyed it (Finder collapsing the tab
/// bar at one tab) answers `kAXErrorInvalidUIElement`, while reading anything
/// from a process that has exited answers `kAXErrorCannotComplete`. Only the
/// first is evidence about this object: the second may be an application that
/// is merely busy, which must stay unresolved rather than be written to.
fn retained_chrome_is_gone(error: &Error) -> bool {
    error.macos_code() == Some(accessibility_sys::kAXErrorInvalidUIElement)
}

/// Resolves a window's retained native chrome anchor from its enumerated direct
/// children.
///
/// accessibility role: `Err` means the list could not be read at all. An
/// unreadable list resolves to "no direct anchor" rather than an unknown control
/// target. A failing read is not evidence that another window owns the element,
/// and rejecting the window on it parked every geometry commit for as long as
/// the application kept failing the read (Telegram 12.8 advertises
/// `AXChildren` and always answers `kAXErrorFailure`). A window that enumerates
/// more than one direct `AXTabGroup` stays an ambiguity the caller rejects
/// instead of guessing.
fn direct_presentation_anchor<T>(children: Result<Vec<(String, T)>>) -> Result<Option<T>> {
    let Ok(children) = children else {
        return Ok(None);
    };
    let mut anchors = children
        .into_iter()
        .filter(|(role, _)| role == "AXTabGroup")
        .map(|(_, child)| child);
    match (anchors.next(), anchors.next()) {
        (None, _) => Ok(None),
        (Some(anchor), None) => Ok(Some(anchor)),
        (Some(_), Some(_)) => Err(Error::InvalidWindow),
    }
}

fn known_window_title(result: Result<String>) -> Result<String> {
    match result {
        Err(error)
            if error.macos_code().is_some_and(|code| {
                code == kAXErrorNoValue || code == kAXErrorAttributeUnsupported
            }) =>
        {
            Ok(String::new())
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn only_the_sentinel_counts_as_a_window_that_is_gone() {
        // The window server writes this rectangle when it could not find the
        // window at all, which is what makes "absent" an answer rather than a
        // failure. Anything else is a read that did not happen.
        let sentinel = CGRect::new(
            CGPoint::new(f64::INFINITY, f64::INFINITY),
            CGSize::new(0.0, 0.0),
        );
        assert!(WindowOS::native_rect_was_absent(sentinel));
        // An untouched output is not evidence that the window is gone. Casting
        // it to integer coordinates would produce a frame instead of an error.
        assert!(!WindowOS::native_rect_was_absent(CGRect::default()));
        assert!(!WindowOS::native_rect_was_absent(CGRect::new(
            CGPoint::new(-560.0, 924.0),
            CGSize::new(600.0, 400.0),
        )));
        assert!(!WindowOS::native_rect_was_absent(CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(600.0, 400.0),
        )));
    }

    #[test]
    fn frame_delta_reports_the_worst_edge_not_the_origin() {
        let base = IRect::new(100, 200, 700, 600);
        assert_eq!(WindowOS::frame_delta(base, base), 0);
        // One point on one edge: a rounding difference between the two sources.
        assert_eq!(
            WindowOS::frame_delta(base, IRect::new(100, 200, 701, 600)),
            1
        );
        assert_eq!(
            WindowOS::frame_delta(base, IRect::new(99, 200, 700, 600)),
            1
        );
        // A resize moves two edges at once and must not be reported as the
        // smaller of them.
        assert_eq!(
            WindowOS::frame_delta(base, IRect::new(100, 200, 800, 700)),
            100
        );
        assert_eq!(
            WindowOS::frame_delta(base, IRect::new(50, 200, 750, 600)),
            50
        );
    }

    #[test]
    fn a_destroyed_retained_object_keeps_asking_for_its_replacement() {
        // A window with no tab bar is not the same as one whose tab bar was
        // destroyed: the application hands the second a NEW object when the bar
        // comes back. Latching `Absent` for it would leave the anchor
        // unreachable — the window could never name a replacement again
        // (Ghostty, measured 2026-09-19).
        assert!(RetainedAnchor::Lost.should_enumerate());
        assert_eq!(RetainedAnchor::Lost.without_anchor(true).state(), "lost");

        // A window that never published an object stays parked: enumerating it
        // again cannot find one, and the read is synchronous on the commit path.
        assert!(!RetainedAnchor::Absent.should_enumerate());
        assert_eq!(
            RetainedAnchor::Absent.without_anchor(true).state(),
            "absent"
        );

        // The first read of a window must enumerate and, finding nothing,
        // park — that is the window that has never had a tab bar.
        assert!(RetainedAnchor::Unenumerated.should_enumerate());
        assert_eq!(
            RetainedAnchor::Unenumerated.without_anchor(true).state(),
            "absent"
        );

        // A FAILED read says nothing about the object, so it must park even a
        // window whose object died rather than re-pay a failing synchronous AX
        // read on every commit attempt (Telegram 12.8 always fails AXChildren).
        assert_eq!(RetainedAnchor::Lost.without_anchor(false).state(), "absent");
    }

    #[test]
    fn only_a_destroyed_retained_object_falls_back_to_the_window_itself() {
        // Measured 2026-09-18: reading the retained `AXTabGroup` after the
        // application destroyed it (Finder hides the tab bar at one tab) answers
        // kAXErrorInvalidUIElement, and reading anything from a process that has
        // exited answers kAXErrorCannotComplete. Only the first is evidence about
        // this object; a busy application must stay unresolved rather than be
        // written to through the window element.
        assert!(retained_chrome_is_gone(&Error::macos(
            "AXWindow",
            accessibility_sys::kAXErrorInvalidUIElement
        )));
        assert!(!retained_chrome_is_gone(&Error::macos(
            "AXWindow",
            accessibility_sys::kAXErrorCannotComplete
        )));
        assert!(!retained_chrome_is_gone(&Error::macos(
            "AXWindow",
            accessibility_sys::kAXErrorFailure
        )));
        assert!(!retained_chrome_is_gone(&Error::InvalidWindow));
    }

    #[test]
    fn an_unreadable_child_list_keeps_the_window_as_its_own_control_target() {
        // Telegram 12.8 advertises AXChildren and always fails the read. That is
        // not evidence that another window owns the element, so it must resolve
        // to "no anchor" instead of an unknown control target: rejecting it
        // suspends every geometry commit for the window indefinitely.
        assert_eq!(
            direct_presentation_anchor::<u8>(Err(Error::macos(
                "AXChildren",
                accessibility_sys::kAXErrorFailure
            )))
            .unwrap(),
            None
        );
        assert_eq!(
            direct_presentation_anchor(Ok(vec![("AXWindow".to_string(), 7u8)])).unwrap(),
            None
        );
        // Exactly one direct tab group keeps that chrome as the anchor.
        assert_eq!(
            direct_presentation_anchor(Ok(vec![
                ("AXWindow".to_string(), 7u8),
                ("AXTabGroup".to_string(), 8u8),
            ]))
            .unwrap(),
            Some(8)
        );
        // Two tab groups stay ambiguous: the caller must reject, not guess.
        assert!(
            direct_presentation_anchor(Ok(vec![
                ("AXTabGroup".to_string(), 8u8),
                ("AXTabGroup".to_string(), 9u8),
            ]))
            .is_err()
        );
    }

    #[test]
    fn window_policy_fallback_evidence_obeys_rules_and_skips_standard_windows() {
        let mut evidence = WindowEvidence {
            role: Some("AXWindow".into()),
            subrole: Some("Quick Look".into()),
            title: Some(String::new()),
            parent: Parent::Application,
            ..Default::default()
        };
        let config = Config::default();
        assert!(evidence.needs_fallback(&config, Some("test")));
        assert_eq!(evidence.admission(&config, Some("test")), Admission::Defer);
        evidence.fallback = window_policy::FallbackEvidence {
            movable: None,
            resizable: None,
            geometry: Some(true),
            surface: Some(true),
            close_button: Some(true),
            minimize_button: Some(false),
        };
        assert_eq!(
            evidence.admission(&config, Some("test")),
            Admission::Track(InitialPlacement::Floating)
        );
        for (track, expected) in [
            (false, Admission::Ignore),
            (true, Admission::Track(InitialPlacement::Tiled)),
        ] {
            let config = Config::try_from(
                format!(r#"{{"windows":{{"rule":{{"track":{track}}}}}}}"#).as_str(),
            )
            .unwrap();
            assert_eq!(evidence.admission(&config, Some("test")), expected);
            assert!(!evidence.needs_fallback(&config, Some("test")));
        }
        // A standard window is admitted on its chrome, which the construction path
        // reads for every candidate; without any window evidence it is a surface.
        // A standard window is admitted on its chrome, which the construction path
        // reads for every candidate. While that evidence is unknown the decision
        // defers — and the fallback's geometry and surface are gathered with it —
        // rather than admitting a surface on its subrole alone.
        evidence.subrole = Some("AXStandardWindow".into());
        evidence.fallback = window_policy::FallbackEvidence::default();
        assert_eq!(evidence.admission(&config, Some("test")), Admission::Defer);
        assert!(evidence.needs_fallback(&config, Some("test")));
        evidence.fallback = window_policy::FallbackEvidence {
            close_button: Some(true),
            minimize_button: Some(false),
            ..Default::default()
        };
        assert_eq!(
            evidence.admission(&config, Some("test")),
            Admission::Track(InitialPlacement::Tiled)
        );
        assert!(!evidence.needs_fallback(&config, Some("test")));
    }

    #[test]
    fn window_policy_distinguishes_absent_titles_from_failed_title_reads() {
        for code in [kAXErrorNoValue, kAXErrorAttributeUnsupported] {
            assert_eq!(
                known_window_title(Err(Error::macos("AXTitle", code))).unwrap(),
                ""
            );
        }
        assert!(known_window_title(Err(Error::InvalidWindow)).is_err());
        assert_eq!(
            known_window_title(Ok("Settings".into())).unwrap(),
            "Settings"
        );
    }

    #[test]
    fn enhanced_ui_first_acquire_and_final_restore_are_atomic() {
        let states = Arc::new(Mutex::new(HashMap::new()));
        let probes = Arc::new(AtomicUsize::new(0));
        let restores = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(Barrier::new(2));
        let acquired = Arc::new(Barrier::new(2));
        let key = EnhancedUiKey::new(42, 7);

        let handles = (0..2)
            .map(|_| {
                let states = Arc::clone(&states);
                let probes = Arc::clone(&probes);
                let restores = Arc::clone(&restores);
                let start = Arc::clone(&start);
                let acquired = Arc::clone(&acquired);
                std::thread::spawn(move || {
                    start.wait();
                    acquire_enhanced_ui_state(&states, key, || {
                        probes.fetch_add(1, Ordering::SeqCst);
                        true
                    });
                    acquired.wait();
                    release_enhanced_ui_state(&states, key, || {
                        restores.fetch_add(1, Ordering::SeqCst);
                    });
                })
            })
            .collect::<Vec<_>>();

        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(probes.load(Ordering::SeqCst), 1);
        assert_eq!(restores.load(Ordering::SeqCst), 1);
        assert!(states.lock().unwrap().is_empty());
    }

    #[test]
    fn enhanced_ui_state_distinguishes_pid_reuse_by_ax_incarnation() {
        let states = Mutex::new(HashMap::new());
        let probes = AtomicUsize::new(0);
        let restores = AtomicUsize::new(0);
        let old_application = EnhancedUiKey::new(42, 7);
        let new_application = EnhancedUiKey::new(42, 8);

        acquire_enhanced_ui_state(&states, old_application, || {
            probes.fetch_add(1, Ordering::SeqCst);
            true
        });
        acquire_enhanced_ui_state(&states, new_application, || {
            probes.fetch_add(1, Ordering::SeqCst);
            true
        });

        assert_ne!(old_application, new_application);
        assert_eq!(probes.load(Ordering::SeqCst), 2);
        assert_eq!(states.lock().unwrap().len(), 2);

        for key in [old_application, new_application] {
            release_enhanced_ui_state(&states, key, || {
                restores.fetch_add(1, Ordering::SeqCst);
            });
        }
        assert_eq!(restores.load(Ordering::SeqCst), 2);
        assert!(states.lock().unwrap().is_empty());
    }

    #[test]
    fn focus_without_raise_is_a_noop_for_the_current_window() {
        let psn = ProcessSerialNumber { high: 1, low: 2 };
        let other_psn = ProcessSerialNumber { high: 1, low: 3 };

        assert!(!focus_without_raise_changes_focus(42, psn, 42, psn));
        assert!(focus_without_raise_changes_focus(42, psn, 43, psn));
        assert!(focus_without_raise_changes_focus(42, psn, 42, other_psn));
    }

    #[test]
    fn only_a_focus_without_a_pointer_press_synthesizes_a_click() {
        // The synthesized click is a substitute for a click that did not happen.
        // A request the pointer itself started already has one.
        assert!(!FocusDelivery::PointerPress.needs_synthesized_click());
        assert!(FocusDelivery::NoPointerPress.needs_synthesized_click());
    }

    #[test]
    fn geometry_readback_refreshes_observation_but_preserves_write_error() {
        let observed = Cell::new(false);
        let actual_frame = IRect::new(10, 20, 310, 220);

        let result = observe_geometry_write_result(
            "test",
            Err(Error::Generic("setter failed".to_string())),
            || {
                observed.set(true);
                Ok(actual_frame)
            },
        );

        assert!(observed.get());
        assert!(matches!(
            result,
            Err(Error::Generic(ref message)) if message == "setter failed"
        ));
    }

    #[test]
    fn stages_partially_applied_width_growth() {
        let previous = IRect::new(-400, 40, 400, 640);
        let actual = IRect::new(-400, 40, 2416, 640);

        assert_eq!(
            resize_staging_origin(previous, actual, 4112),
            Some(Origin::new(-1696, 40))
        );

        let nearly_complete = IRect::new(-2056, 40, 2016, 640);
        assert_eq!(
            resize_staging_origin(actual, nearly_complete, 4112),
            Some(Origin::new(-2096, 40))
        );
    }

    #[test]
    fn does_not_stage_fixed_size_or_completed_resizes() {
        let fixed = IRect::new(0, 40, 230, 448);
        assert_eq!(resize_staging_origin(fixed, fixed, 4112), None);

        let previous = IRect::new(0, 40, 800, 640);
        let completed = IRect::new(0, 40, 4112, 640);
        assert_eq!(resize_staging_origin(previous, completed, 4112), None);
    }
}
