//! AppKit/NSWorkspace notifications that represent system-wide fact changes.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSRunningApplication, NSWorkspace,
    NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceApplicationKey,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidHideApplicationNotification,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
    NSWorkspaceDidUnhideApplicationNotification,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol};
use spool_domain::{ProcessId, SystemEvent, SystemEventObserving};
use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;

type ObserverToken = Retained<ProtocolObject<dyn NSObjectProtocol>>;
type EventCallback = Rc<RefCell<Option<Box<dyn FnMut(SystemEvent)>>>>;

/// Production source for application, Space, and display lifecycle events.
pub struct SystemEventSources {
    on_event: EventCallback,
    registrations: Vec<(Retained<NSNotificationCenter>, ObserverToken)>,
}

impl Default for SystemEventSources {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemEventSources {
    pub fn new() -> Self {
        Self {
            on_event: Rc::new(RefCell::new(None)),
            registrations: Vec::new(),
        }
    }

    fn register(
        &mut self,
        center: Retained<NSNotificationCenter>,
        name: &'static objc2_foundation::NSNotificationName,
        event: SystemEvent,
    ) {
        let callback = Rc::clone(&self.on_event);
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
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

impl SystemEventObserving for SystemEventSources {
    fn set_on_event(&mut self, on_event: Option<Box<dyn FnMut(SystemEvent)>>) {
        *self.on_event.borrow_mut() = on_event;
    }

    fn start(&mut self) -> Result<(), String> {
        if !self.registrations.is_empty() {
            return Ok(());
        }
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        self.register(
            workspace.clone(),
            unsafe { NSWorkspaceDidActivateApplicationNotification },
            SystemEvent::ApplicationActivated,
        );
        self.register(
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
        Ok(())
    }

    fn stop(&mut self) {
        for (center, token) in self.registrations.drain(..) {
            unsafe { center.removeObserver(token.as_ref()) };
        }
    }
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
