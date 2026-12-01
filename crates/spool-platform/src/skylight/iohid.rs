use super::gesture::{
    COMPANION_GESTURE_EVENT_TYPE, DOCK_CONTROL_EVENT_TYPE, DOCK_SWIPE_HID_TYPE, DockSwipeStep,
    GESTURE_EVENT_TYPE, GESTURE_HID_TYPE, GESTURE_PHASE, HORIZONTAL_SWIPE_MOTION, SWIPE_MOTION,
    SWIPE_PHASE_ENDED, SWIPE_POSITION_VALUE, SWIPE_POSITION_X, SWIPE_PROGRESS, SWIPE_VELOCITY_X,
};
use objc2_core_foundation::{CFData, CFRetained};
use objc2_core_graphics::{CGEvent, CGEventFlags};

unsafe extern "C" {
    /// The clock a CGEvent timestamp is expressed in. Only consulted when a
    /// freshly created event reports a zero timestamp, so the serialized IOHID
    /// payload still carries a plausible one.
    fn mach_absolute_time() -> u64;
}

/// CGEvent field carrying the serialized raw IOHID queue (0x106D). The plain
/// setters cannot write it, so it is appended to the event's serialized form.
const RAW_IOHID_PAYLOAD_TAG: u16 = 4205;

// IOHID queue payload layout, as serialized by the measured construction.
// Everything is little-endian; field names follow the reverse-engineered
// `IOHIDSystemQueueElementHeader` / `IOHIDFluidTouchGestureData` /
// `IOHIDVelocityEventData` layout.
const QUEUE_HEADER_SIZE: u32 = 28;
const FLUID_TOUCH_GESTURE_SIZE: u32 = 40;
const FLUID_TOUCH_GESTURE_TYPE: u32 = 23;
const VELOCITY_EVENT_SIZE: u32 = 28;
const VELOCITY_EVENT_TYPE: u32 = 9;
const DOCK_PRIMARY_GESTURE_FLAVOR: u16 = 3;

/// The Gesture(29) companion macOS 27 requires after each DockControl event.
pub(super) fn companion_gesture_event() -> Option<CFRetained<CGEvent>> {
    let event = CGEvent::new(None)?;
    CGEvent::set_flags(Some(&event), CGEventFlags::empty());
    CGEvent::set_integer_value_field(
        Some(&event),
        GESTURE_EVENT_TYPE,
        COMPANION_GESTURE_EVENT_TYPE,
    );
    Some(event)
}

pub(super) fn augmented_dock_swipe(step: &DockSwipeStep) -> Option<CFRetained<CGEvent>> {
    // A null source keeps the user's held modifiers out of the synthetic
    // event: the switch may be requested from an `alt+<n>` hotkey, and the
    // gesture must not carry that Option flag into the WindowServer.
    let event = CGEvent::new(None)?;
    CGEvent::set_flags(Some(&event), CGEventFlags::empty());
    CGEvent::set_integer_value_field(Some(&event), GESTURE_EVENT_TYPE, DOCK_CONTROL_EVENT_TYPE);
    CGEvent::set_integer_value_field(Some(&event), GESTURE_HID_TYPE, DOCK_SWIPE_HID_TYPE);
    CGEvent::set_integer_value_field(Some(&event), GESTURE_PHASE, i64::from(step.phase));
    CGEvent::set_double_value_field(Some(&event), SWIPE_PROGRESS, step.progress);
    CGEvent::set_integer_value_field(Some(&event), SWIPE_MOTION, HORIZONTAL_SWIPE_MOTION);
    CGEvent::set_double_value_field(Some(&event), SWIPE_POSITION_X, SWIPE_POSITION_VALUE);
    if step.phase == SWIPE_PHASE_ENDED {
        CGEvent::set_double_value_field(Some(&event), SWIPE_VELOCITY_X, step.velocity_x);
    }
    let timestamp = match CGEvent::timestamp(Some(&event)) {
        0 => unsafe { mach_absolute_time() },
        timestamp => timestamp,
    };
    let payload = raw_iohid_payload(timestamp, step);
    augment_with_raw_payload(&event, &payload)
}

/// Appends the raw IOHID payload under field 4205 by round-tripping the event
/// through its serialized form: that field carries a length-prefixed blob and
/// the plain setters cannot write it.
fn augment_with_raw_payload(event: &CGEvent, payload: &[u8]) -> Option<CFRetained<CGEvent>> {
    let data = CGEvent::new_data(None, Some(event))?;
    let mut bytes = data.to_vec();
    // The serialized-event format must be version 2 (header 00 00 00 02).
    if bytes.len() < 4 || bytes[..4] != [0, 0, 0, 2] {
        return None;
    }
    let length = u16::try_from(payload.len()).ok()?;
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(&RAW_IOHID_PAYLOAD_TAG.to_be_bytes());
    bytes.extend_from_slice(payload);
    let data = CFData::from_bytes(&bytes);
    CGEvent::from_data(None, Some(&data))
}

/// Serialized raw IOHID queue: a queue header, one fluid-touch gesture record
/// and — on the ended phase, where the fling velocity is set — one velocity
/// record. macOS 27 validates synthetic Dock swipes against this blob; without
/// it the Dock ignores the gesture.
pub(super) fn raw_iohid_payload(timestamp: u64, step: &DockSwipeStep) -> Vec<u8> {
    let include_velocity = step.velocity_x != 0.0 || step.phase == SWIPE_PHASE_ENDED;
    let mut payload = Vec::with_capacity(
        (QUEUE_HEADER_SIZE + FLUID_TOUCH_GESTURE_SIZE) as usize
            + if include_velocity {
                VELOCITY_EVENT_SIZE as usize
            } else {
                0
            },
    );
    // IOHIDSystemQueueElementHeader (28 bytes).
    push_le(&mut payload, timestamp);
    push_le(&mut payload, 0u64); // sender_id
    push_le(&mut payload, 0u32); // options
    push_le(&mut payload, 0u32); // attribute_length
    push_le(&mut payload, if include_velocity { 2u32 } else { 1 }); // event_count
    // IOHIDFluidTouchGestureData (40 bytes): 16-byte base + fields.
    push_le(&mut payload, FLUID_TOUCH_GESTURE_SIZE); // base.size
    push_le(&mut payload, FLUID_TOUCH_GESTURE_TYPE); // base.type
    push_le(&mut payload, (u32::from(step.phase) & 0xFF) << 24); // base.options
    payload.extend_from_slice(&[0, 0, 0, 0]); // base.depth + reserved[3]
    push_le(&mut payload, fixed_16_16(SWIPE_POSITION_VALUE)); // position_x
    push_le(&mut payload, fixed_16_16(0.0)); // position_y
    push_le(&mut payload, 0i32); // position_z
    // swipe_mask (field 115 is never set, so the measured event carries 0).
    push_le(&mut payload, 0u32);
    push_le(&mut payload, HORIZONTAL_SWIPE_MOTION as u16); // gesture_motion
    push_le(&mut payload, DOCK_PRIMARY_GESTURE_FLAVOR); // gesture_flavor
    push_le(&mut payload, fixed_16_16(step.progress)); // swipe_progress
    if include_velocity {
        // IOHIDVelocityEventData (28 bytes): 16-byte base + 3 velocities.
        push_le(&mut payload, VELOCITY_EVENT_SIZE); // base.size
        push_le(&mut payload, VELOCITY_EVENT_TYPE); // base.type
        push_le(&mut payload, 0u32); // base.options
        payload.extend_from_slice(&[1, 0, 0, 0]); // base.depth = 1 + reserved
        push_le(&mut payload, fixed_16_16(step.velocity_x)); // velocity_x
        push_le(&mut payload, fixed_16_16(0.0)); // velocity_y
        push_le(&mut payload, 0i32); // velocity_z
    }
    payload
}

/// 16.16 fixed-point, keeping the measured construction's guard against a
/// non-zero `f64` collapsing to a signless zero.
pub(super) fn fixed_16_16(value: f64) -> i32 {
    let fixed = (value * 65536.0) as i64 as i32;
    if fixed == 0 && value != 0.0 {
        if value > 0.0 { 1 } else { -1 }
    } else {
        fixed
    }
}

pub(super) fn push_le(bytes: &mut Vec<u8>, value: impl LeBytes) {
    value.push_le(bytes);
}

/// The integer widths the IOHID payload packs, all little-endian.
pub(super) trait LeBytes {
    fn push_le(self, bytes: &mut Vec<u8>);
}

impl LeBytes for u16 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}

impl LeBytes for u32 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}

impl LeBytes for u64 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}

impl LeBytes for i32 {
    fn push_le(self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.to_le_bytes());
    }
}
