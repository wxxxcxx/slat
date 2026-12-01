use objc2_app_kit::NSApplicationActivationPolicy;

/// Upper bound on applications the daemon observes *in anticipation* of a
/// window: everything running at startup plus applications reported by launch
/// and activation events.
///
/// Applications that already own a managed window bypass this budget because
/// dropping their observation would lose the facts the engine renders. The
/// bound only limits speculative coverage; past it, a new application keeps
/// working through the one-second Session Window Set poll.
pub(crate) const MAX_PROACTIVE_APPLICATIONS: usize = 64;

/// The part of AppKit's activation policy that decides observation scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ApplicationRole {
    /// A foreground application with a Dock entry and a menu bar.
    Regular,
    /// A menu-bar-only application that can still own real windows.
    Accessory,
    /// A background agent or XPC service; AX observers for these mostly fail
    /// and their transient windows are not user layout targets.
    Prohibited,
}

impl ApplicationRole {
    pub(super) fn from_policy(policy: NSApplicationActivationPolicy) -> Self {
        if policy == NSApplicationActivationPolicy::Regular {
            Self::Regular
        } else if policy == NSApplicationActivationPolicy::Accessory {
            Self::Accessory
        } else {
            Self::Prohibited
        }
    }

    /// The startup sweep only covers Dock applications.
    ///
    /// Reading `AXWindows` for every accessory and background process at
    /// startup is the expensive part -- an unresponsive helper costs the full
    /// messaging timeout -- and the one-second poll still covers their windows.
    const fn observed_at_startup(self) -> bool {
        matches!(self, Self::Regular)
    }

    /// A launch or activation event is the moment a user-facing window can
    /// appear, including from a menu-bar application, so only background-only
    /// processes stay out of scope.
    const fn observed_on_event(self) -> bool {
        !matches!(self, Self::Prohibited)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ObservationTrigger {
    Startup,
    LaunchOrActivation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProactiveAdmission {
    Observe,
    AlreadyTracked,
    OutOfScope,
    LimitReached,
}

/// Decide whether one application may be observed before it owns a window.
///
/// Kept as a pure function so the scope and budget rules are deterministic and
/// testable without starting the AX worker.
pub(super) fn admit_proactive(
    trigger: ObservationTrigger,
    role: ApplicationRole,
    already_tracked: bool,
    observed: usize,
    limit: usize,
) -> ProactiveAdmission {
    if already_tracked {
        return ProactiveAdmission::AlreadyTracked;
    }
    let in_scope = match trigger {
        ObservationTrigger::Startup => role.observed_at_startup(),
        ObservationTrigger::LaunchOrActivation => role.observed_on_event(),
    };
    if !in_scope {
        return ProactiveAdmission::OutOfScope;
    }
    if observed >= limit {
        return ProactiveAdmission::LimitReached;
    }
    ProactiveAdmission::Observe
}
