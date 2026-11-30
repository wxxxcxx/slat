//! Input-shape installation and the handle-freezing content view.
//!
//! The shape rules live in `input_shape::ShapeModel`; this module only owns the
//! AppKit-facing half: the panel's window number, the install call, and the
//! view that freezes the shape between mouse down and mouse up.
//!
//! The shape lives in shared state because the content view's mouse handlers
//! must update it without borrowing the presenter that owns the panel.

use objc2::{
    ClassType, DefinedClass, MainThreadOnly, define_class, msg_send,
    rc::{Allocated, Retained},
};
use objc2_app_kit::{NSEvent, NSView};
use objc2_foundation::NSRect;
use spool_domain::Rect;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use objc2_quartz_core::CALayer;
use spool_domain::PresentationColor;

use super::input_shape::{self, ShapeModel};

/// The interactive handle pill layer both carriers draw (the Underlay's Split
/// Handles and the Overlay's Slot Drag Handle), styled from the presentation
/// spec. Ticket 03 replaces the Slot Drag Handle's pill with the six-dot grip;
/// the constants stay single-sourced in `spool-domain::presentation`.
pub(crate) fn handle_pill_layer(
    color: PresentationColor,
    alpha: f64,
    corner_radius: f64,
    z: f64,
) -> objc2::rc::Retained<CALayer> {
    let layer = CALayer::new();
    layer.setBackgroundColor(Some(
        &super::presentation::color(color)
            .colorWithAlphaComponent(alpha)
            .CGColor(),
    ));
    layer.setCornerRadius(corner_radius);
    layer.setMasksToBounds(true);
    layer.setZPosition(z);
    layer
}

/// The installed shape plus the state machine that decides when to reinstall.
pub(crate) struct ShapeState {
    window_number: Cell<isize>,
    model: RefCell<ShapeModel>,
}

impl ShapeState {
    pub(crate) fn new(window_frame: Rect) -> Self {
        Self {
            window_number: Cell::new(0),
            model: RefCell::new(ShapeModel::new(window_frame)),
        }
    }

    pub(crate) fn set_window_number(&self, number: isize) {
        self.window_number.set(number);
    }

    /// Re-express the pinned handle rectangles against a moved or resized
    /// window without touching the handle set: the next install translates
    /// them into the new window-local coordinates.
    pub(crate) fn set_window_frame(&self, window_frame: Rect) {
        self.model.borrow_mut().set_window_frame(window_frame);
    }

    /// The window-local rectangles currently installed.
    pub(crate) fn applied(&self) -> Vec<Rect> {
        self.model.borrow().applied().to_vec()
    }

    /// Install the panel frame and handle set in one pass. The private call
    /// costs ~12-19 us, so a presentation pass must not issue it twice.
    pub(crate) fn update(&self, window_frame: Rect, handles: Vec<Rect>) -> Result<(), String> {
        {
            let mut model = self.model.borrow_mut();
            model.set_window_frame(window_frame);
            model.set_handles(handles);
        }
        self.recompute()
    }

    pub(crate) fn set_handles(&self, handles: Vec<Rect>) -> Result<(), String> {
        self.model.borrow_mut().set_handles(handles);
        self.recompute()
    }

    pub(crate) fn begin_drag(&self) {
        self.model.borrow_mut().begin_drag();
    }

    pub(crate) fn end_drag(&self) {
        self.model.borrow_mut().end_drag();
        if self.recompute().is_err()
            && input_shape::apply_to_window(self.window_number.get(), &[]).is_ok()
        {
            // Fail safe: a failed shrink must not keep the larger pre-drag
            // union installed. The next presentation pass retries the real
            // layout (the applied set is deliberately left stale).
            self.model.borrow_mut().note_applied(Vec::new());
        }
    }

    pub(crate) fn release_freeze(&self) -> Result<(), String> {
        if self.model.borrow_mut().end_drag() {
            self.recompute()
        } else {
            Ok(())
        }
    }

    fn recompute(&self) -> Result<(), String> {
        let local = self.model.borrow().desired();
        match input_shape::apply_to_window(self.window_number.get(), &local) {
            Ok(()) => {
                self.model.borrow_mut().note_applied(local);
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

/// The content view's press hook: `true` on mouse down, `false` on mouse up.
type PressHook = Box<dyn Fn(bool)>;

pub(crate) struct InteractionContentViewIvars {
    shape: Rc<ShapeState>,
    /// Same-frame press feedback for the Overlay's Slot Drag grip
    /// (ADR-0043 §3). The Underlay never installs one; a `None` hook
    /// costs nothing.
    press_hook: RefCell<Option<PressHook>>,
}

define_class!(
    // SAFETY: NSView supports subclassing; this view only flips a shared flag.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = InteractionContentViewIvars]
    pub(crate) struct InteractionContentView;

    impl InteractionContentView {
        #[unsafe(method_id(initWithFrame:shapeState:))]
        fn init_with_frame_shape_state(
            this: Allocated<Self>,
            frame: NSRect,
            shape_state: *const c_void,
        ) -> Retained<Self> {
            // SAFETY: `with_frame` hands over exactly one `Rc::into_raw`.
            let shape = unsafe { Rc::from_raw(shape_state.cast::<ShapeState>()) };
            let this = this.set_ivars(InteractionContentViewIvars {
                shape,
                press_hook: RefCell::new(None),
            });
            unsafe { msg_send![super(this), initWithFrame: frame] }
        }

        /// Spool is a background accessory app, so the first click on a handle
        /// must work without activating it.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: Option<&NSEvent>) {
            self.ivars().shape.begin_drag();
            if let Some(hook) = self.ivars().press_hook.borrow().as_ref() {
                hook(true);
            }
        }

        /// Recompute immediately: the daemon's matching mouse-up handling runs
        /// before AppKit dispatches this event, so waiting for another
        /// presentation pass could leave a pre-drag union installed.
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: Option<&NSEvent>) {
            if let Some(hook) = self.ivars().press_hook.borrow().as_ref() {
                hook(false);
            }
            self.ivars().shape.end_drag();
        }
    }
);

impl InteractionContentView {
    pub(crate) fn with_frame(frame: NSRect, shape: Rc<ShapeState>) -> Retained<Self> {
        let pointer = Rc::into_raw(shape).cast::<c_void>();
        let view: Allocated<Self> = unsafe { msg_send![Self::class(), alloc] };
        unsafe { msg_send![view, initWithFrame: frame, shapeState: pointer] }
    }

    /// The shared shape state this view freezes between mouse down and mouse
    /// up. The Overlay presenter reads the applied rectangles for its facts.
    pub(crate) fn shape_state(&self) -> Rc<ShapeState> {
        self.ivars().shape.clone()
    }

    /// Install the same-frame press feedback hook (the Overlay's Slot Drag
    /// grip). The hook runs on the main thread inside mouse down / mouse up.
    pub(crate) fn set_press_hook(&self, hook: PressHook) {
        *self.ivars().press_hook.borrow_mut() = Some(hook);
    }
}
