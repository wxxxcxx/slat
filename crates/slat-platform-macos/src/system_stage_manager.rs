//! Stage Manager state from `com.apple.WindowManager`, pushed on NSWorkspace changes.

use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidHideApplicationNotification,
    NSWorkspaceDidUnhideApplicationNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNumber, NSObjectProtocol, NSString, NSUserDefaults,
};
use slat_platform_api::legacy::{StageManagerObservation, StageManagerObserving};
use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;

type ObserverToken = Retained<ProtocolObject<dyn NSObjectProtocol>>;
type StageManagerCallback = Rc<RefCell<Option<Box<dyn FnMut(StageManagerObservation)>>>>;

/// Production adapter for the global Stage Manager preference. AppKit/defaults
/// access stays here; the domain and daemon receive only the boolean fact.
pub struct SystemStageManagerObserver {
    on_change: StageManagerCallback,
    registrations: Vec<(Retained<NSNotificationCenter>, ObserverToken)>,
}

impl Default for SystemStageManagerObserver {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemStageManagerObserver {
    pub fn new() -> Self {
        Self {
            on_change: Rc::new(RefCell::new(None)),
            registrations: Vec::new(),
        }
    }

    fn read_stage_manager() -> Result<bool, String> {
        #[cfg(debug_assertions)]
        if let Ok(value) = std::env::var("SLAT_E2E_STAGE_MANAGER") {
            return match value.as_str() {
                "on" => Ok(true),
                "off" => Ok(false),
                _ => Err(format!(
                    "invalid SLAT_E2E_STAGE_MANAGER value {value:?}; expected 'on' or 'off'"
                )),
            };
        }

        let suite = NSString::from_str("com.apple.WindowManager");
        let defaults = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&suite))
            .ok_or_else(|| "NSUserDefaults rejected com.apple.WindowManager".to_string())?;
        let key = NSString::from_str("GloballyEnabled");
        let Some(value) = defaults.objectForKey(&key) else {
            return Ok(false);
        };
        value
            .downcast::<NSNumber>()
            .map(|number| number.boolValue())
            .map_err(|_| "GloballyEnabled is not an NSNumber".to_string())
    }

    fn register_refresh(
        &mut self,
        center: &Retained<NSNotificationCenter>,
        name: &'static objc2_foundation::NSNotificationName,
    ) {
        let callback = Rc::clone(&self.on_change);
        let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            let observation = match Self::read_stage_manager() {
                Ok(enabled) => StageManagerObservation::Enabled(enabled),
                Err(reason) => StageManagerObservation::Failed(reason),
            };
            if let Some(callback) = callback.borrow_mut().as_mut() {
                callback(observation);
            }
        });
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        self.registrations.push((center.clone(), token));
    }
}

impl StageManagerObserving for SystemStageManagerObserver {
    fn set_on_change(&mut self, on_change: Option<Box<dyn FnMut(StageManagerObservation)>>) {
        *self.on_change.borrow_mut() = on_change;
    }

    fn read(&self) -> Result<bool, String> {
        Self::read_stage_manager()
    }

    fn start(&mut self) -> Result<(), String> {
        self.registrations.clear();
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        for name in [
            unsafe { NSWorkspaceActiveSpaceDidChangeNotification },
            unsafe { NSWorkspaceDidActivateApplicationNotification },
            unsafe { NSWorkspaceDidHideApplicationNotification },
            unsafe { NSWorkspaceDidUnhideApplicationNotification },
        ] {
            self.register_refresh(&center, name);
        }
        Ok(())
    }

    fn stop(&mut self) {
        self.registrations.clear();
    }
}
