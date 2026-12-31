use super::types::{ActionCallback, LocalMonitorBackend, SessionTapBackend};
use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use slat_platform_api::legacy::{KeyBindingTable, KeyModifiers};
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

#[derive(Default)]
pub(super) struct SystemSessionTap {
    event_tap: Option<CFRetained<CFMachPort>>,
    run_loop_source: Option<CFRetained<objc2_core_foundation::CFRunLoopSource>>,
    callback_context: Option<NonNull<EventTapContext>>,
    recovery_count: Rc<Cell<u32>>,
}

struct EventTapContext {
    table: KeyBindingTable,
    on_action: ActionCallback,
    tap: Cell<*mut CFMachPort>,
    recovery_count: Rc<Cell<u32>>,
}

impl SessionTapBackend for SystemSessionTap {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String> {
        self.stop();

        let recovery_count = Rc::clone(&self.recovery_count);
        let context = Box::new(EventTapContext {
            table,
            on_action,
            tap: Cell::new(std::ptr::null_mut()),
            recovery_count,
        });
        let context =
            NonNull::new(Box::into_raw(context)).expect("boxed hotkey context is non-null");
        let mask = 1_u64 << CGEventType::KeyDown.0;
        let tap = match unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(event_tap_callback),
                context.as_ptr().cast::<c_void>(),
            )
        } {
            Some(tap) => tap,
            None => {
                drop(unsafe { Box::from_raw(context.as_ptr()) });
                return Err("CGEventTap creation failed".into());
            }
        };

        unsafe { context.as_ref().tap.set(CFRetained::as_ptr(&tap).as_ptr()) };
        let source = match CFMachPort::new_run_loop_source(None, Some(&tap), 0) {
            Some(source) => source,
            None => {
                CFMachPort::invalidate(&tap);
                drop(unsafe { Box::from_raw(context.as_ptr()) });
                return Err("CGEventTap run-loop source creation failed".into());
            }
        };
        if let Some(main_loop) = CFRunLoop::main() {
            main_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        } else {
            CFMachPort::invalidate(&tap);
            drop(unsafe { Box::from_raw(context.as_ptr()) });
            return Err("main CFRunLoop unavailable for CGEventTap".into());
        }
        CGEvent::tap_enable(&tap, true);
        self.event_tap = Some(tap);
        self.run_loop_source = Some(source);
        self.callback_context = Some(context);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(tap) = self.event_tap.take() {
            CGEvent::tap_enable(&tap, false);
            if let Some(source) = self.run_loop_source.take()
                && let Some(main_loop) = CFRunLoop::main()
            {
                main_loop.remove_source(Some(&source), unsafe { kCFRunLoopCommonModes });
            }
            CFMachPort::invalidate(&tap);
        }
        self.run_loop_source = None;
        if let Some(context) = self.callback_context.take() {
            drop(unsafe { Box::from_raw(context.as_ptr()) });
        }
    }

    fn is_enabled(&self) -> bool {
        Self::is_enabled(self)
    }

    fn disable_for_probe(&mut self) {
        Self::disable_for_probe(self);
    }

    fn recover_if_disabled(&mut self) -> bool {
        Self::recover_if_disabled(self)
    }

    fn recovery_count(&self) -> u32 {
        Self::recovery_count(self)
    }
}

impl SystemSessionTap {
    fn is_enabled(&self) -> bool {
        self.event_tap
            .as_ref()
            .is_some_and(|tap| CGEvent::tap_is_enabled(tap))
    }

    fn disable_for_probe(&mut self) {
        if let Some(tap) = &self.event_tap {
            CGEvent::tap_enable(tap, false);
        }
    }

    fn recover_if_disabled(&mut self) -> bool {
        let Some(tap) = &self.event_tap else {
            return false;
        };
        recover_tap(tap, &self.recovery_count)
    }

    fn recovery_count(&self) -> u32 {
        self.recovery_count.get()
    }
}

unsafe extern "C-unwind" fn event_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    user_info: *mut c_void,
) -> *mut CGEvent {
    let Some(context) = NonNull::new(user_info.cast::<EventTapContext>()) else {
        return event.as_ptr();
    };
    let context = unsafe { context.as_ref() };

    if event_type == CGEventType::TapDisabledByTimeout
        || event_type == CGEventType::TapDisabledByUserInput
    {
        let tap = context.tap.get();
        if !tap.is_null() {
            let tap = unsafe { &*tap };
            let _ = recover_tap(tap, &context.recovery_count);
        }
        return event.as_ptr();
    }

    if event_type != CGEventType::KeyDown {
        return event.as_ptr();
    }

    let modifiers = modifiers_from_cg_flags(CGEvent::flags(Some(unsafe { event.as_ref() })));
    let key_code = CGEvent::integer_value_field(
        Some(unsafe { event.as_ref() }),
        CGEventField::KeyboardEventKeycode,
    ) as u16;
    if let Some(command) = context.table.command(modifiers, key_code) {
        return if (context.on_action)(command) {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        };
    }
    event.as_ptr()
}

fn recover_tap(tap: &CFMachPort, recovery_count: &Cell<u32>) -> bool {
    if !CGEvent::tap_is_enabled(tap) {
        CGEvent::tap_enable(tap, true);
        recovery_count.set(recovery_count.get() + 1);
    }
    CGEvent::tap_is_enabled(tap)
}

#[derive(Default)]
pub(super) struct SystemLocalMonitor {
    monitor: Option<Retained<AnyObject>>,
}

impl LocalMonitorBackend for SystemLocalMonitor {
    fn start(&mut self, table: KeyBindingTable, on_action: ActionCallback) -> Result<(), String> {
        self.stop();
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let event_ref = unsafe { event.as_ref() };
            let modifiers = modifiers_from_ns_flags(event_ref.modifierFlags());
            if let Some(command) = table.command(modifiers, event_ref.keyCode()) {
                if on_action(command) {
                    std::ptr::null_mut()
                } else {
                    event.as_ptr()
                }
            } else {
                event.as_ptr()
            }
        });
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
        };
        self.monitor = monitor;
        if self.monitor.is_some() {
            Ok(())
        } else {
            Err("NSEvent local monitor creation failed".into())
        }
    }

    fn stop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
    }
}

pub(super) fn modifiers_from_cg_flags(flags: CGEventFlags) -> KeyModifiers {
    let mut modifiers = KeyModifiers::empty();
    if flags.contains(CGEventFlags::MaskCommand) {
        modifiers.insert(KeyModifiers::COMMAND);
    }
    if flags.contains(CGEventFlags::MaskAlternate) {
        modifiers.insert(KeyModifiers::OPTION);
    }
    if flags.contains(CGEventFlags::MaskControl) {
        modifiers.insert(KeyModifiers::CONTROL);
    }
    if flags.contains(CGEventFlags::MaskShift) {
        modifiers.insert(KeyModifiers::SHIFT);
    }
    modifiers
}

fn modifiers_from_ns_flags(flags: NSEventModifierFlags) -> KeyModifiers {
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
