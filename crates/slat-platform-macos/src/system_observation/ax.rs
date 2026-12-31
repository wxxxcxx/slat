use super::worker::ObserverContext;
use crate::accessibility;
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::CFString;
use slat_platform_api::legacy::WindowFactChange;
use std::ffi::c_void;
use std::ptr::NonNull;

unsafe extern "C" {
    pub(super) fn CFHash(value: *const c_void) -> usize;
}

pub(super) fn is_observable_window(facts: &accessibility::AXWindowFacts) -> bool {
    facts
        .subrole
        .as_deref()
        .is_some_and(|subrole| subrole.ends_with("StandardWindow"))
        && facts.is_resizable
        && facts.has_titlebar
}

pub(super) fn add_notification(
    observer: &AXObserver,
    element: &AXUIElement,
    name: &str,
    context: *mut c_void,
) -> Result<(), String> {
    let error = unsafe { observer.add_notification(element, &CFString::from_str(name), context) };
    if error == AXError::Success || error == AXError::NotificationAlreadyRegistered {
        Ok(())
    } else {
        Err(format!(
            "AXObserverAddNotification({name}) failed with AXError({})",
            error.0
        ))
    }
}

/// What one AX notification can contradict in the published snapshot.
///
/// A move, resize, minimize or restore changes one window's facts. A window
/// that appeared or vanished changes the window list itself, which is only a
/// fact once the whole inventory has been read again (ADR-0032).
pub(super) fn observation_scope(
    change: WindowFactChange,
) -> crate::window_snapshot::InvalidationScope {
    use crate::window_snapshot::InvalidationScope as Scope;
    match change {
        WindowFactChange::Appeared(_) | WindowFactChange::Vanished(_) => Scope::Inventory,
        WindowFactChange::Moved(window_id)
        | WindowFactChange::Resized(window_id)
        | WindowFactChange::Minimized(window_id)
        | WindowFactChange::Restored(window_id) => Scope::Window(window_id),
    }
}

pub(super) fn element_key(element: &AXUIElement) -> usize {
    unsafe { CFHash((element as *const AXUIElement).cast()) }
}

pub(super) unsafe extern "C-unwind" fn ax_changed(
    _observer: NonNull<AXObserver>,
    element: NonNull<AXUIElement>,
    notification: NonNull<CFString>,
    context: *mut c_void,
) {
    let Some(context) = (unsafe { context.cast::<ObserverContext>().as_ref() }) else {
        return;
    };
    let pid = context.pid;
    let worker = context.worker.clone();
    let name = unsafe { notification.as_ref().to_string() };
    let window_id = unsafe { accessibility::window_id_of(element.as_ref()) }
        .ok()
        .flatten();
    let key = unsafe { CFHash(element.as_ptr().cast()) };
    if let Some(worker) = worker.upgrade() {
        worker.borrow_mut().receive(pid, name, window_id, key);
    }
}
