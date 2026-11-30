//! Stand-in presentation and snapshot-target values.

use crate::{
    DisplayInfo, LiveWindow, Rect, Size, SpaceId, WindowId, WindowScreenshot,
    owner_display_for_any, restore::frame_is_visible, visible_space_for_window,
};

pub type StandIn = WindowId;

/// What a stand-in shows. There is a single content kind: a snapshot that may
/// not have arrived yet. `Snapshot(None)` means "keep the previous frame if
/// there is one; otherwise show the backdrop and badge".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandInContent {
    Snapshot(Option<WindowScreenshot>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapshotTarget {
    pub target_aspect_ratio: f64,
    pub best_capture_size: Size,
}

/// Presence of one resident proxy window (ADR-0038 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProxyFacts {
    pub window_id: WindowId,
    /// Whether the proxy is on screen (`Shown`); `false` is `Hidden`.
    pub shown: bool,
    /// The Spool-owned platform window number, once the WindowServer assigned
    /// one. A never-shown proxy may still answer `None`.
    pub window_number: Option<WindowId>,
}

/// The resident proxy windows one presenter owns, shown or hidden.
///
/// `resident` counts existence and `shown` counts presence, so a hidden proxy
/// stays in the inventory. Only retirement removes one. Presentation facts
/// (`presented_windows`, `presented_standins`, `stand_in_at`) cover shown
/// proxies only, which is what keeps a hidden proxy out of click routing and
/// Space reconciliation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyInventory {
    pub resident: usize,
    pub shown: usize,
    pub proxies: Vec<ProxyFacts>,
}

/// Engine-facing side effects for the snapshot proxy state.
///
/// The concrete Apple window implementation lives in `spool-platform`. The
/// snapshot registration methods let the daemon's coordinator invalidate late
/// worker results without moving that policy into the platform adapter.
pub trait StandInPresenter {
    fn present(&mut self, stand_in: StandIn, rect: Rect, content: StandInContent);
    fn dismiss(&mut self, stand_in: StandIn);
    /// Raise the real window above its stand-in without dismissing the cover.
    /// Maximize uses this to reveal the target before its frame write lands;
    /// the stand-in is dismissed by a later layout/reconcile pass.
    fn reveal_real(&mut self, _stand_in: StandIn) {}
    /// Fade the stand-in control cluster in or out. The band stays resident.
    fn set_controls_visible(&mut self, _stand_in: StandIn, _visible: bool) {}
    /// Replace what the cluster shows: which buttons exist, which are enabled,
    /// and which one the pointer is on.
    fn present_controls(
        &mut self,
        _stand_in: StandIn,
        _controls: crate::StandInControlsPresentation,
    ) {
    }
    /// Show or close the Control Menu anchored to one stand-in's green
    /// control. `None` closes it; at most one menu is open at a time.
    fn present_control_menu(
        &mut self,
        _stand_in: StandIn,
        _menu: Option<crate::StandInControlMenuPresentation>,
    ) {
    }
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
    /// The platform window number Spool owns for a presented stand-in.
    ///
    /// Space reconciliation queries this number with the desktop's existing
    /// window-Space read. Presenters that do not own real platform windows
    /// (fakes) return `None` and are skipped by that reconciliation.
    fn stand_in_window_number(&self, _stand_in: StandIn) -> Option<WindowId> {
        None
    }
    /// The frame of the platform window Spool owns for a presented stand-in.
    /// This reads Spool's own window, never the real application window.
    fn stand_in_window_frame(&self, _stand_in: StandIn) -> Option<Rect> {
        None
    }
    /// Order every Spool-owned proxy window out and drop it. Shutdown calls
    /// this; `dismiss` only hides, so resuming does not rebuild windows.
    fn retire_all(&mut self) {}
    /// Every resident proxy, shown or hidden, with its presence and platform
    /// window number (ADR-0038 §5). Presenters without proxy windows answer the
    /// empty inventory, which is also what a presenter that never presented
    /// reports.
    fn proxy_inventory(&self) -> ProxyInventory {
        ProxyInventory::default()
    }
    /// Settle a finished presentation from the facts that decided its landing.
    ///
    /// `Hide` keeps the historical dismissal for presenters that have no
    /// resident proxy; `KeepShown` leaves the cover up. The platform presenter
    /// overrides both: `Hide` orders the resident proxy out without dropping it
    /// (ADR-0038 §5), so the same window is reused.
    fn settle(&mut self, stand_in: StandIn, landing: StandInLanding) {
        if landing == StandInLanding::Hide {
            self.dismiss(stand_in);
        }
    }

    /// Start one AppKit-native flight of the stand-in window toward `rect`
    /// (ADR-0044 §3): a single animation interpolating origin and size
    /// together, `duration_ms` long. The caller cancels any running flight
    /// first; the completion callback only registers the fact — the engine
    /// loop boundary drains it (`drain_completed_stand_in_animations`).
    /// Presenters without platform windows do nothing.
    ///
    /// Returns whether the flight actually started. `false` means no
    /// completion will ever fire — the caller must emit its failure
    /// diagnostic and drop the flight state so a later pass re-routes from
    /// live facts instead of waiting forever (failures must stay visible,
    /// engineering rule 5).
    fn animate_stand_in_frame(
        &mut self,
        _stand_in: StandIn,
        _rect: Rect,
        _duration_ms: u64,
    ) -> bool {
        true
    }

    /// Cancel a stand-in's in-flight AppKit animation without moving it.
    /// Every new flight and every endpoint commit calls this first: the
    /// spike proved a plain frame write does not interrupt a running
    /// animation, so cancel must be explicit (ADR-0044 §2).
    fn cancel_stand_in_animation(&mut self, _stand_in: StandIn) {}

    /// The stand-ins whose AppKit animation completed since the last drain.
    /// Completions from canceled or superseded flights are filtered here;
    /// presenters without real animations answer the empty list.
    fn drain_completed_stand_in_animations(&mut self) -> Vec<StandIn> {
        Vec::new()
    }
}

/// What a finished stand-in presentation owes the screen.
///
/// A stand-in may only be withdrawn (`Hide`) when every fact says the real
/// window can be shown at the target. Any "no", and any unreadable fact, keeps
/// the cover up (`KeepShown`): a desktop hole is worse than a stale cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInLanding {
    /// The real window is visibly at the target; take the proxy off screen.
    Hide,
    /// The real window cannot be shown there (or that cannot be proven);
    /// keep the proxy on screen.
    KeepShown,
}

/// Whether the layout pass's write landed.
///
/// Mirrors the three outcomes of [`crate::LayoutWindowStatus`] that matter for
/// the landing decision. Anything else (a skipped or unreadable pass) counts
/// as a refusal: it is not evidence that the real window moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInWrite {
    /// The write request returned success. The live frame still has to agree.
    Written,
    /// The write failed, or this pass issued none.
    Rejected,
    /// The application kept answering the same different frame.
    ApplicationClamped,
}

impl StandInWrite {
    /// Map one window's layout result onto the write outcome.
    pub fn from_layout_status(status: &crate::LayoutWindowStatus) -> Self {
        use crate::LayoutWindowStatus;
        match status {
            LayoutWindowStatus::Written(_) => Self::Written,
            LayoutWindowStatus::Skipped(crate::LayoutWindowReason::ApplicationClamped) => {
                Self::ApplicationClamped
            }
            LayoutWindowStatus::Skipped(_) | LayoutWindowStatus::Rejected { .. } => Self::Rejected,
        }
    }
}

/// Every fact one landing decision reads.
///
/// Each read is `Option`: `None` means the read failed or answered nothing, and
/// the decision treats it as "cannot show", never as success.
#[derive(Debug, Clone, Copy)]
pub struct StandInLandingFacts<'a> {
    /// The live window read (`WindowReading::live_window`).
    pub live: Option<&'a LiveWindow>,
    /// The frame this presentation targeted and asked the real window to take.
    pub target: Rect,
    /// `DisplayAndSpaceReading::spaces_of_window` (`Ok(None)` is also `None`).
    pub window_spaces: Option<&'a [SpaceId]>,
    /// The display inventory; `None` when it could not be read.
    pub displays: Option<&'a [DisplayInfo]>,
    /// The write outcome from the layout pass.
    pub write: StandInWrite,
}

/// Decide whether a finished presentation may withdraw its stand-in.
///
/// Rules, in order (ADR-0038 §5):
/// 1. the write landed and was not clamped;
/// 2. the live window was read, is neither minimized nor hidden, and its live
///    frame agrees with the target;
/// 3. the target frame fits the owner display's `visible_frame`;
/// 4. at least one of the window's Spaces is currently visible.
///
/// Every check must pass for [`StandInLanding::Hide`]. The first failure —
/// including an unreadable fact — returns [`StandInLanding::KeepShown`].
pub fn stand_in_landing(facts: &StandInLandingFacts<'_>) -> StandInLanding {
    use crate::layout::rectangles_within_tolerance;

    if facts.write != StandInWrite::Written {
        return StandInLanding::KeepShown;
    }
    let Some(live) = facts.live else {
        return StandInLanding::KeepShown;
    };
    if live.is_minimized || live.is_hidden {
        return StandInLanding::KeepShown;
    }
    let Some(live_frame) = live.frame else {
        return StandInLanding::KeepShown;
    };
    // A clamped write lands somewhere else; the target is not where the window
    // is, so the cover still has to stand in for it.
    if !rectangles_within_tolerance(facts.target, live_frame) {
        return StandInLanding::KeepShown;
    }
    let (Some(displays), Some(spaces)) = (facts.displays, facts.window_spaces) else {
        return StandInLanding::KeepShown;
    };
    let Some(owner) = owner_display_for_any(displays, spaces) else {
        return StandInLanding::KeepShown;
    };
    if !frame_is_visible(facts.target, &[owner.visible_frame]) {
        return StandInLanding::KeepShown;
    }
    if visible_space_for_window(displays, spaces).is_none() {
        return StandInLanding::KeepShown;
    }
    StandInLanding::Hide
}

#[cfg(test)]
mod tests {
    use super::{StandInLanding, StandInLandingFacts, StandInWrite, stand_in_landing};
    use crate::{
        DisplayId, DisplayInfo, LiveWindow, ProcessId, Rect, SpaceId, SpaceInfo, SpaceType, Window,
        WindowId, WindowLayer,
    };

    const TARGET: Rect = Rect::new(100.0, 100.0, 800.0, 600.0);

    fn display(current: Option<u64>, listed: &[u64]) -> DisplayInfo {
        DisplayInfo {
            id: DisplayId("main".into()),
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
            menu_bar_height: 25.0,
            spaces: Some(
                listed
                    .iter()
                    .map(|id| SpaceInfo {
                        id: SpaceId(*id),
                        kind: SpaceType::UserDesktop,
                    })
                    .collect(),
            ),
            current_space: current.map(SpaceId),
            name: "main".into(),
            is_active: true,
        }
    }

    fn live(frame: Rect) -> LiveWindow {
        LiveWindow {
            window: Window {
                id: WindowId(9),
                pid: ProcessId(9),
                app_name: Some("app".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: None,
            },
            frame: Some(frame),
            title: None,
            subrole: None,
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    /// Every fact says the real window is what the user now sees.
    fn showable() -> (LiveWindow, DisplayInfo) {
        (live(TARGET), display(Some(1), &[1]))
    }

    fn landing(facts: &StandInLandingFacts<'_>) -> StandInLanding {
        stand_in_landing(facts)
    }

    #[test]
    fn every_fact_agreeing_hides_the_proxy() {
        let (window, screen) = showable();
        let displays = [screen];
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: TARGET,
                window_spaces: Some(&[SpaceId(1)]),
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::Hide
        );
    }

    /// The table the ticket asks for: exactly one fact says "cannot", every
    /// other fact is the fully showable baseline.
    #[test]
    fn any_single_disagreeing_fact_keeps_the_proxy_shown() {
        type Mutation = Box<dyn Fn(&mut LiveWindow, &mut DisplayInfo)>;
        let cases: Vec<(&str, Mutation)> = vec![
            (
                "target Space is not visible",
                Box::new(|_window, screen| {
                    *screen = display(Some(2), &[1, 2]);
                }),
            ),
            (
                "target frame is off screen",
                Box::new(|_window, _screen| {}),
            ),
            (
                "window is minimized",
                Box::new(|window, _screen| window.is_minimized = true),
            ),
            (
                "window is hidden",
                Box::new(|window, _screen| window.is_hidden = true),
            ),
            (
                "live frame does not agree with the target",
                Box::new(|window, _screen| window.frame = Some(Rect::new(0.0, 0.0, 10.0, 10.0))),
            ),
            (
                "live frame is unreadable",
                Box::new(|window, _screen| window.frame = None),
            ),
        ];

        for (name, mutate) in cases {
            let (mut window, mut screen) = showable();
            mutate(&mut window, &mut screen);
            // The off-screen case needs the target itself out of the display.
            let target = if name == "target frame is off screen" {
                Rect::new(5000.0, 5000.0, 800.0, 600.0)
            } else {
                TARGET
            };
            if name == "target frame is off screen" {
                window.frame = Some(target);
            }
            let displays = [screen];
            assert_eq!(
                landing(&StandInLandingFacts {
                    live: Some(&window),
                    target,
                    window_spaces: Some(&[SpaceId(1)]),
                    displays: Some(&displays),
                    write: StandInWrite::Written,
                }),
                StandInLanding::KeepShown,
                "the `{name}` fact alone must keep the cover up"
            );
        }
    }

    #[test]
    fn a_write_that_did_not_land_keeps_the_proxy_shown() {
        let (window, screen) = showable();
        let displays = [screen];
        for write in [StandInWrite::Rejected, StandInWrite::ApplicationClamped] {
            assert_eq!(
                landing(&StandInLandingFacts {
                    live: Some(&window),
                    target: TARGET,
                    window_spaces: Some(&[SpaceId(1)]),
                    displays: Some(&displays),
                    write,
                }),
                StandInLanding::KeepShown,
                "{write:?} is not evidence the real window is there"
            );
        }
    }

    /// A read that fails or answers nothing is "cannot show", never "shows".
    #[test]
    fn unreadable_facts_are_never_read_as_success() {
        let (window, screen) = showable();
        let displays = [screen];

        assert_eq!(
            landing(&StandInLandingFacts {
                live: None,
                target: TARGET,
                window_spaces: Some(&[SpaceId(1)]),
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::KeepShown,
            "an unreadable live window keeps the cover"
        );
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: TARGET,
                window_spaces: None,
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::KeepShown,
            "an unreadable/absent Space membership keeps the cover"
        );
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: TARGET,
                window_spaces: Some(&[SpaceId(1)]),
                displays: None,
                write: StandInWrite::Written,
            }),
            StandInLanding::KeepShown,
            "an unreadable display inventory keeps the cover"
        );
    }

    #[test]
    fn a_space_no_display_lists_keeps_the_proxy_shown() {
        let (window, screen) = showable();
        let displays = [screen];
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: TARGET,
                window_spaces: Some(&[SpaceId(7)]),
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::KeepShown,
            "no owner display means no visible_frame to prove the target fits"
        );
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: TARGET,
                window_spaces: Some(&[]),
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::KeepShown,
            "an empty membership is not a visible Space"
        );
    }

    #[test]
    fn the_frame_visibility_rule_is_the_restore_one() {
        // Touching the visible frame's edge is visible; one point past is not.
        let (mut window, screen) = showable();
        let displays = [screen];
        let at_edge = Rect::new(0.0, 25.0, 1920.0, 1030.0);
        window.frame = Some(at_edge);
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: at_edge,
                window_spaces: Some(&[SpaceId(1)]),
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::Hide
        );
        let past_edge = Rect::new(0.0, 25.0, 1920.5, 1030.0);
        window.frame = Some(past_edge);
        assert_eq!(
            landing(&StandInLandingFacts {
                live: Some(&window),
                target: past_edge,
                window_spaces: Some(&[SpaceId(1)]),
                displays: Some(&displays),
                write: StandInWrite::Written,
            }),
            StandInLanding::KeepShown
        );
    }
}
