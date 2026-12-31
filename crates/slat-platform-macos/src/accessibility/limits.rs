use super::element::AXWindowFacts;
use slat_platform_api::legacy::{ReadError, WindowLimits, WindowLimitsAvailability};
use std::sync::atomic::{AtomicU8, Ordering};

const AVAILABILITY_UNKNOWN: u8 = 0;
const AVAILABILITY_AVAILABLE: u8 = 1;
const AVAILABILITY_UNSUPPORTED: u8 = 2;

/// Process-wide memory of whether one optional AX attribute can answer.
///
/// `AXMinSize` / `AXMaxSize` are absent from every macOS 27 window element the
/// AX survey probed (five applications, ten reads per attribute wherever a
/// window was reachable, none among the 28–29 advertised attribute names; see
/// `.scratch/ax-api-survey/ax-limits-availability.md`). Accessibility reports
/// that as `kAXErrorAttributeUnsupported` (-25205), a property of the element
/// type rather than of one window: no later window can answer either. Paying
/// that discovery once per process instead of once per window per snapshot
/// generation is the whole point of this cache.
///
/// Only an explicit `AttributeUnsupported` answer is remembered as
/// unsupported. A timeout or a permission denial leaves the attribute unknown
/// so the next read retries, and any answered read records `Available`; every
/// later window is still read because the value is per-window.
#[derive(Debug)]
pub(super) struct AttributeAvailabilityCache {
    state: AtomicU8,
}

impl AttributeAvailabilityCache {
    pub(crate) const fn new() -> Self {
        Self {
            state: AtomicU8::new(AVAILABILITY_UNKNOWN),
        }
    }

    pub(crate) fn state(&self) -> AttributeAvailability {
        match self.state.load(Ordering::Relaxed) {
            AVAILABILITY_AVAILABLE => AttributeAvailability::Available,
            AVAILABILITY_UNSUPPORTED => AttributeAvailability::Unsupported,
            _ => AttributeAvailability::Unknown,
        }
    }

    /// Read through the cache.
    ///
    /// While support is unknown this runs `read` once and remembers the
    /// conclusion; afterwards an unsupported attribute costs no AX round trip
    /// at all. Two threads racing the first probe can both read, but the
    /// conclusion they store is the same, so the cost is bounded and the state
    /// never regresses.
    pub(super) fn read<T>(
        &self,
        read: &mut impl FnMut() -> AttributeRead<T>,
    ) -> Result<Option<T>, ReadError> {
        match self.state() {
            AttributeAvailability::Unsupported => Ok(None),
            AttributeAvailability::Available => apply_attribute_read(read()),
            AttributeAvailability::Unknown => {
                let outcome = read();
                match &outcome {
                    AttributeRead::Read(_) => {
                        self.state.store(AVAILABILITY_AVAILABLE, Ordering::Relaxed)
                    }
                    AttributeRead::Unsupported => self
                        .state
                        .store(AVAILABILITY_UNSUPPORTED, Ordering::Relaxed),
                    // An unreadable attempt says nothing about support, so the
                    // next read probes again instead of skipping forever.
                    AttributeRead::Failed(_) => {}
                }
                apply_attribute_read(outcome)
            }
        }
    }
}

/// A process-wide cache shared by every window and every `SystemDesktop`.
pub(super) static MIN_SIZE_AVAILABILITY: AttributeAvailabilityCache =
    AttributeAvailabilityCache::new();
pub(super) static MAX_SIZE_AVAILABILITY: AttributeAvailabilityCache =
    AttributeAvailabilityCache::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AttributeAvailability {
    Unknown,
    Available,
    Unsupported,
}

/// One attempt to read an optional AX attribute.
#[derive(Debug)]
pub(super) enum AttributeRead<T> {
    /// Accessibility answered. `None` is a legitimate `kAXErrorNoValue`.
    Read(Option<T>),
    /// `kAXErrorAttributeUnsupported`: this element type does not have it.
    Unsupported,
    /// The read failed for a reason that may clear; retry on a later read.
    Failed(ReadError),
}

pub(super) fn apply_attribute_read<T>(outcome: AttributeRead<T>) -> Result<Option<T>, ReadError> {
    match outcome {
        AttributeRead::Read(value) => Ok(value),
        AttributeRead::Unsupported => Ok(None),
        AttributeRead::Failed(error) => Err(error),
    }
}

/// Whether Accessibility can report window size limits at all on this host.
///
/// Both attributes must have concluded `Unsupported` before the answer is
/// [`WindowLimitsAvailability::WindowServerOnly`]; one supported attribute still
/// makes Accessibility a source.
pub(crate) fn window_limits_availability() -> WindowLimitsAvailability {
    combine_window_limits_availability(MIN_SIZE_AVAILABILITY.state(), MAX_SIZE_AVAILABILITY.state())
}

pub(super) fn combine_window_limits_availability(
    min: AttributeAvailability,
    max: AttributeAvailability,
) -> WindowLimitsAvailability {
    match (min, max) {
        (AttributeAvailability::Unsupported, AttributeAvailability::Unsupported) => {
            WindowLimitsAvailability::WindowServerOnly
        }
        (AttributeAvailability::Available, _) | (_, AttributeAvailability::Available) => {
            WindowLimitsAvailability::Accessibility
        }
        _ => WindowLimitsAvailability::Unknown,
    }
}

pub(crate) fn apply_attribute_limits(limits: &mut WindowLimits, facts: &AXWindowFacts) {
    *limits = limits.conservative_merge(WindowLimits {
        min_width: facts.min_width,
        min_height: facts.min_height,
        max_width: facts.max_width,
        max_height: facts.max_height,
        min_width_known: facts.min_width_known,
        min_height_known: facts.min_height_known,
        max_width_known: facts.max_width_known,
        max_height_known: facts.max_height_known,
    });
}
