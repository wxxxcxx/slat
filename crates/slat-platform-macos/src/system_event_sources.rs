//! AppKit/NSWorkspace notifications that represent system-wide fact changes.

use crate::system_focus_source::FocusChangeSource;
use crate::system_handover_events::{HandoverEventRelay, NoopDiagnostics};
use block2::RcBlock;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSEvent, NSEventMask, NSEventModifierFlags,
    NSEventType, NSRunningApplication, NSScreen, NSWorkspace,
    NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceApplicationKey,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidHideApplicationNotification,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
    NSWorkspaceDidUnhideApplicationNotification,
};
use objc2_core_graphics::CGEvent;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint};
use slat_core::KeyModifiers;
use slat_platform_api::legacy::{
    DiagnosticsReporting, PointerEvent, PointerEventObserving, PointerOrigin, ProcessId,
    SystemEvent, SystemEventObserving,
};
use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;

type ObserverToken = Retained<ProtocolObject<dyn NSObjectProtocol>>;
type EventCallback = Rc<RefCell<Option<Box<dyn FnMut(SystemEvent)>>>>;
type PointerCallback = Rc<RefCell<Option<Box<dyn FnMut(PointerEvent)>>>>;

#[allow(dead_code)]
enum PointerMonitorBlock {
    Global(RcBlock<dyn Fn(NonNull<NSEvent>)>),
    Local(RcBlock<dyn Fn(NonNull<NSEvent>) -> *mut NSEvent>),
}

/// Production source for application, Space, and display lifecycle events.
pub struct SystemEventSources {
    on_event: EventCallback,
    registrations: Vec<(Retained<NSNotificationCenter>, ObserverToken)>,
    /// The coalesced focus reader both focus sources feed.
    focus: FocusChangeSource,
    /// Receives SkyLight `1325`/`1326` events and delivers them through the
    /// thread-safe handover callback.
    handover: HandoverEventRelay,
}

impl Default for SystemEventSources {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemEventSources {
    /// Must be called on the AppKit main thread: the focus drain it registers
    /// invokes a main-thread-only callback.
    pub fn new() -> Self {
        Self::new_with_diagnostics(Box::new(NoopDiagnostics))
    }

    pub fn new_with_diagnostics(diagnostics: Box<dyn DiagnosticsReporting>) -> Self {
        Self::new_with_tick(diagnostics, None, None)
    }

    /// Production constructor: register the focus debounce with the shared
    /// implementation tick hub and wake the single tick scheduler when a
    /// notification arrives from a worker thread.
    pub fn new_with_tick(
        diagnostics: Box<dyn DiagnosticsReporting>,
        tick: Option<&crate::tick::MacosTickHub>,
        wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let on_event: EventCallback = Rc::new(RefCell::new(None));
        let focus = FocusChangeSource::with_tick(Rc::clone(&on_event), tick, wake);
        Self {
            on_event,
            registrations: Vec::new(),
            focus,
            handover: HandoverEventRelay::new(diagnostics),
        }
    }

    /// Install the thread-safe sink for SkyLight handover events.
    pub fn set_on_handover_event(&mut self, on_event: Option<Box<dyn FnMut(SystemEvent) + Send>>) {
        self.handover.set_on_event(on_event);
    }

    /// The handle the window observer uses to report Accessibility focus
    /// changes. Clone it freely: every clone feeds the same coalesced drain.
    pub fn focus_change_signal(&self) -> crate::system_focus_source::FocusChangeSignal {
        self.focus.signal()
    }

    /// Register a notification that only means "the system focus fact may have
    /// moved", feeding the same debounced read as the AX callback.
    fn register_focus_change(
        &mut self,
        center: Retained<NSNotificationCenter>,
        name: &'static objc2_foundation::NSNotificationName,
    ) {
        let signal = self.focus_change_signal();
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            signal.notify();
        });
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        self.registrations.push((center, token));
    }

    fn register(
        &mut self,
        center: Retained<NSNotificationCenter>,
        name: &'static objc2_foundation::NSNotificationName,
        event: SystemEvent,
    ) {
        let callback = Rc::clone(&self.on_event);
        let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
            let pid = application_pid(unsafe { notification.as_ref() });
            crate::window_snapshot::WindowSnapshotCache::invalidate_if_initialized(
                invalidation_scope(event, pid),
            );
            if let Some(callback) = callback.borrow_mut().as_mut() {
                callback(event);
            }
        });
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        self.registrations.push((center, token));
    }

    /// Register an event whose payload names the application it happened to.
    ///
    /// The daemon uses the PID to attach an AX observer before a newly
    /// launched application creates its first window; a notification without
    /// the application object cannot serve that purpose and is dropped.
    fn register_application(
        &mut self,
        center: Retained<NSNotificationCenter>,
        name: &'static objc2_foundation::NSNotificationName,
        make: fn(ProcessId) -> SystemEvent,
    ) {
        let callback = Rc::clone(&self.on_event);
        let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
            let Some(pid) = application_pid(unsafe { notification.as_ref() }) else {
                return;
            };
            let event = make(pid);
            crate::window_snapshot::WindowSnapshotCache::invalidate_if_initialized(
                invalidation_scope(event, Some(pid)),
            );
            if let Some(callback) = callback.borrow_mut().as_mut() {
                callback(event);
            }
        });
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        self.registrations.push((center, token));
    }
    fn register_termination(
        &mut self,
        center: Retained<NSNotificationCenter>,
        name: &'static objc2_foundation::NSNotificationName,
    ) {
        let callback = Rc::clone(&self.on_event);
        let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
            let Some(pid) = application_pid(unsafe { notification.as_ref() }) else {
                return;
            };
            crate::window_snapshot::WindowSnapshotCache::invalidate_if_initialized(
                crate::window_snapshot::InvalidationScope::Inventory,
            );
            if let Some(callback) = callback.borrow_mut().as_mut() {
                callback(SystemEvent::ApplicationTerminated(pid));
            }
        });
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        self.registrations.push((center, token));
    }
}

/// Production source for global and local pointer input.
pub struct SystemPointerInput {
    on_pointer_event: PointerCallback,
    monitors: Vec<Retained<AnyObject>>,
    pointer_blocks: Vec<PointerMonitorBlock>,
}

impl Default for SystemPointerInput {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemPointerInput {
    pub fn new() -> Self {
        Self {
            on_pointer_event: Rc::new(RefCell::new(None)),
            monitors: Vec::new(),
            pointer_blocks: Vec::new(),
        }
    }

    pub fn pointer_monitor_count(&self) -> usize {
        self.monitors.len()
    }

    fn install_pointer_monitors(&mut self) {
        let mask = NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseUp
            | NSEventMask::LeftMouseDragged
            | NSEventMask::MouseMoved;
        let global_callback = Rc::clone(&self.on_pointer_event);
        let global = RcBlock::new(move |event: NonNull<NSEvent>| {
            if let Some(callback) = global_callback.borrow_mut().as_mut() {
                dispatch_pointer_event(unsafe { event.as_ref() }, PointerOrigin::Global, callback);
            }
        });
        if let Some(monitor) = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global)
        {
            self.monitors.push(monitor);
            self.pointer_blocks
                .push(PointerMonitorBlock::Global(global));
        }

        let local_callback = Rc::clone(&self.on_pointer_event);
        let local = RcBlock::new(move |event: NonNull<NSEvent>| {
            if let Some(callback) = local_callback.borrow_mut().as_mut() {
                dispatch_pointer_event(unsafe { event.as_ref() }, PointerOrigin::Local, callback);
            }
            event.as_ptr()
        });
        unsafe {
            if let Some(monitor) =
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local)
            {
                self.monitors.push(monitor);
                self.pointer_blocks.push(PointerMonitorBlock::Local(local));
            }
        }
    }
}

impl SystemEventObserving for SystemEventSources {
    fn set_on_event(&mut self, on_event: Option<Box<dyn FnMut(SystemEvent)>>) {
        *self.on_event.borrow_mut() = on_event;
    }

    fn set_on_handover_event(&mut self, on_event: Option<Box<dyn FnMut(SystemEvent) + Send>>) {
        self.handover.set_on_event(on_event);
    }

    fn start(&mut self) -> Result<(), String> {
        if !self.registrations.is_empty() {
            return Ok(());
        }
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        self.register_application(
            workspace.clone(),
            unsafe { NSWorkspaceDidActivateApplicationNotification },
            SystemEvent::ApplicationActivated,
        );
        // An application activation is also a focus change: the frontmost
        // application's focused window becomes the system focus. Same
        // debounce, same single read — this is what makes `Cmd+Tab` play a
        // ring even when no AX callback reaches our observer.
        self.register_focus_change(workspace.clone(), unsafe {
            NSWorkspaceDidActivateApplicationNotification
        });
        self.register_application(
            workspace.clone(),
            unsafe { NSWorkspaceDidLaunchApplicationNotification },
            SystemEvent::ApplicationLaunched,
        );
        self.register_termination(workspace.clone(), unsafe {
            NSWorkspaceDidTerminateApplicationNotification
        });
        self.register(
            workspace.clone(),
            unsafe { NSWorkspaceDidHideApplicationNotification },
            SystemEvent::ApplicationHidden,
        );
        self.register(
            workspace.clone(),
            unsafe { NSWorkspaceDidUnhideApplicationNotification },
            SystemEvent::ApplicationUnhidden,
        );
        self.register(
            workspace.clone(),
            unsafe { NSWorkspaceActiveSpaceDidChangeNotification },
            SystemEvent::SpaceChanged,
        );
        self.register(
            NSNotificationCenter::defaultCenter(),
            unsafe { NSApplicationDidChangeScreenParametersNotification },
            SystemEvent::DisplaysChanged,
        );
        self.handover.start();
        Ok(())
    }

    fn stop(&mut self) {
        self.handover.stop();
        for (center, token) in self.registrations.drain(..) {
            unsafe { center.removeObserver(token.as_ref()) };
        }
    }
}

impl PointerEventObserving for SystemPointerInput {
    fn set_on_pointer_event(&mut self, on_event: Option<Box<dyn FnMut(PointerEvent)>>) {
        *self.on_pointer_event.borrow_mut() = on_event;
    }

    fn start(&mut self) {
        if self.monitors.is_empty() {
            self.install_pointer_monitors();
        }
    }

    fn stop(&mut self) {
        for monitor in self.monitors.drain(..) {
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
        self.pointer_blocks.clear();
    }
}

fn dispatch_pointer_event(
    event: &NSEvent,
    origin: PointerOrigin,
    callback: &mut Box<dyn FnMut(PointerEvent)>,
) {
    let Some(point) = pointer_event_location(event, origin) else {
        return;
    };
    match event.r#type() {
        event_type if event_type == NSEventType::LeftMouseDown => {
            callback(PointerEvent::MouseDown {
                modifiers: key_modifiers(event.modifierFlags()),
                origin,
                point,
            })
        }
        event_type if event_type == NSEventType::LeftMouseDragged => {
            callback(PointerEvent::MouseDragged { origin, point })
        }
        event_type if event_type == NSEventType::MouseMoved => {
            callback(PointerEvent::MouseMoved { origin, point })
        }
        event_type if event_type == NSEventType::LeftMouseUp => {
            callback(PointerEvent::MouseUp { origin, point })
        }
        _ => {}
    }
}

fn pointer_event_location(
    event: &NSEvent,
    origin: PointerOrigin,
) -> Option<slat_platform_api::legacy::Point> {
    if let Some(event) = event.CGEvent() {
        let location = CGEvent::location(Some(&event));
        return finite_point(location.x, location.y);
    }

    let marker = MainThreadMarker::new()?;
    let screens = NSScreen::screens(marker);
    if screens.count() == 0 {
        return None;
    }
    let primary_frame = screens.objectAtIndex(0).frame();
    let flip_height = primary_frame.origin.y + primary_frame.size.height;
    let window_origin = match origin {
        PointerOrigin::Global => None,
        PointerOrigin::Local => Some(event.window(marker)?.frame().origin),
    };
    engine_event_point(event.locationInWindow(), window_origin, flip_height)
}

fn engine_event_point(
    location: NSPoint,
    window_origin: Option<NSPoint>,
    flip_height: f64,
) -> Option<slat_platform_api::legacy::Point> {
    if !location.x.is_finite()
        || !location.y.is_finite()
        || !flip_height.is_finite()
        || window_origin.is_some_and(|origin| !origin.x.is_finite() || !origin.y.is_finite())
    {
        return None;
    }
    let origin = window_origin.unwrap_or(NSPoint::new(0.0, 0.0));
    finite_point(location.x + origin.x, flip_height - (location.y + origin.y))
}

fn finite_point(x: f64, y: f64) -> Option<slat_platform_api::legacy::Point> {
    (x.is_finite() && y.is_finite()).then_some(slat_platform_api::legacy::Point::new(x, y))
}

fn key_modifiers(flags: NSEventModifierFlags) -> KeyModifiers {
    let mut modifiers = KeyModifiers::empty();
    if flags.contains(NSEventModifierFlags::Command) {
        modifiers.insert(KeyModifiers::COMMAND);
    }
    if flags.contains(NSEventModifierFlags::Option) {
        modifiers.insert(KeyModifiers::OPTION);
    }
    if flags.contains(NSEventModifierFlags::Control) {
        modifiers.insert(KeyModifiers::CONTROL);
    }
    if flags.contains(NSEventModifierFlags::Shift) {
        modifiers.insert(KeyModifiers::SHIFT);
    }
    modifiers
}

/// What one workspace notification can contradict in the published snapshot.
///
/// Activation, hiding and unhiding change one application's facts; a launch,
/// termination, Space change or display change can change which windows exist
/// or which ones `AXWindows` enumerates at all.
fn invalidation_scope(
    event: SystemEvent,
    pid: Option<ProcessId>,
) -> crate::window_snapshot::InvalidationScope {
    use crate::window_snapshot::InvalidationScope as Scope;
    let application = match event {
        SystemEvent::ApplicationActivated(event_pid) => Some(event_pid),
        SystemEvent::ApplicationHidden | SystemEvent::ApplicationUnhidden => pid,
        _ => None,
    };
    application.map_or(Scope::Inventory, Scope::Application)
}

fn application_pid(notification: &NSNotification) -> Option<ProcessId> {
    let user_info = notification.userInfo()?;
    let application = user_info
        .objectForKey(unsafe { NSWorkspaceApplicationKey })?
        .downcast::<NSRunningApplication>()
        .ok()?;
    let pid = application.processIdentifier();
    (pid > 0).then_some(ProcessId(pid))
}

#[allow(dead_code)]
const _: Option<fn(SystemEvent)> = None;

#[cfg(test)]
mod tests {
    use super::engine_event_point;
    use objc2_foundation::NSPoint;
    use slat_platform_api::legacy::Point;

    #[test]
    fn ns_event_point_uses_event_time_location_and_flips_to_engine_coordinates() {
        assert_eq!(
            engine_event_point(NSPoint::new(300.0, 700.0), None, 1_000.0),
            Some(Point::new(300.0, 300.0))
        );
        assert_eq!(
            engine_event_point(
                NSPoint::new(50.0, 20.0),
                Some(NSPoint::new(100.0, 200.0)),
                1_000.0
            ),
            Some(Point::new(150.0, 780.0))
        );
    }

    #[test]
    fn missing_or_nonfinite_ns_event_location_is_dropped() {
        assert_eq!(
            engine_event_point(NSPoint::new(0.0, 0.0), None, f64::NAN),
            None
        );
        assert_eq!(
            engine_event_point(NSPoint::new(f64::NAN, 0.0), None, 1_000.0),
            None
        );
    }
}
