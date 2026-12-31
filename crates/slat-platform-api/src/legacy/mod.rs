//! Pure Slat domain types, engine commands, and capability ports.

mod backdrop;
mod chain;
mod config;
mod engine;
mod floating;
mod floating_geometry;
mod focus;
mod ids {
    use slat_core::{LogicalWindowId, WindowId};

    /// Transitional 1:1 bridge between OS surface identity and logical identity.
    pub(crate) fn legacy_surface_to_logical(surface: WindowId) -> LogicalWindowId {
        LogicalWindowId(u64::from(surface.0))
    }

    /// Transitional 1:1 bridge, see [`legacy_surface_to_logical`].
    pub(crate) fn legacy_logical_to_surface(logical: LogicalWindowId) -> WindowId {
        debug_assert!(
            logical.0 <= u64::from(u32::MAX),
            "logical window id exceeds the transitional surface range"
        );
        WindowId(u32::try_from(logical.0).unwrap_or(u32::MAX))
    }
}
mod keybinding;
mod known_spaces;
mod layout;
mod layout_presentation;
mod native_anim;
mod observation;
mod overlay;
mod pointer;
mod presentation;
mod restore;
mod rules;
mod slot_drag;
mod standin;
mod tree;
mod window;

pub use backdrop::{
    BackdropCandidates, BackdropPresenting, BackdropRouting, BackdropSurface, BackdropSurfaceKey,
    backdrop_surfaces, route_backdrop_surfaces, route_backdrop_surfaces_with, surface_window,
};
pub use chain::{
    DEFAULT_SLOT_RATIO, SlotProfile, WindowChain, WindowChainEntry, spine_leaf_id,
    spine_slot_for_split_id, spine_split_id, spine_split_orientation, spine_tree,
};
pub use config::{
    BackdropConfig, BackdropStateConfig, DEFAULT_RATIO_PRESETS, DEFAULT_RATIO_STEP, FocusWrapping,
    LAYOUT_TRANSITION_DURATION_DEFAULT_MS, LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutConfig,
    LayoutPadding, OffscreenCorner, RATIO_SHARE_MAX, RATIO_SHARE_MIN,
    SPACE_STRETCH_DURATION_MAX_MS, SPACE_SWITCH_ANIMATION_DEFAULT,
    SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS, STANDIN_FADE_OUT_DURATION_DEFAULT_MS,
    STANDIN_FADE_OUT_DURATION_MAX_MS, SpaceSwitchAnimation, StandInControlsConfig,
    TOAST_DEFAULT_DURATION_MS, ToastConfig, ToastPosition, ToastStrokeConfig,
};
pub use engine::{
    CloseWindowOutcome, ContainerSwapOutcome, ContainerSwapRejection, EngineCommand,
    EngineCommandResult, EngineFacts, FullscreenOutcome, MaximizeOutcome, PauseReason,
    QuitAppOutcome,
};
pub use floating::{
    MaximizeWindowDisposition, WindowClass, WindowClassifier, WindowFacts, is_non_standard_window,
    maximize_window_disposition,
};
pub use floating_geometry::{
    FloatingGeometry, FloatingMoveOutcome, GeometryOutcome, MOVE_STEP, RESIZE_STEP,
    SETTLE_POLL_INTERVAL_MILLIS, SETTLE_TIMEOUT_MILLIS,
};
pub use focus::{FocusCommand, FocusDirection, FocusOwner, container_under_point, needs_placement};
pub use keybinding::{
    HotkeyAction, HotkeyCommand, HotkeyCommandError, KeyBinding, KeyBindingTable, KeyChord,
    KeyChordError, KeyModifiers,
};
pub use known_spaces::{
    ActiveSpaceOutcome, ChainEdge, ContainerSpaceMoveOutcome, ContainerSpaceMoveRejection,
    KnownSpaceState, KnownSpaceSwitchOutcome, KnownSpaceView, KnownSpaces, LayoutRatioAction,
    LiveWindowReconcileOutcome, MaximizeExit, MaximizeLayer, MaximizeState, MonocleDecision,
    MonocleFocusFact, SlotProfileEditOutcome, SpaceCreationOutcome, WindowInsertError,
    monocle_decision,
};
pub use layout::{
    FrameTransition, InteractivePreview, InteractivePreviewEntry, InterruptibleLayoutPresentation,
    LayoutEffect, LayoutMemory, LayoutPassReport, LayoutWindowReason, LayoutWindowReport,
    LayoutWindowStatus, MaximizeExitPlacement, MaximizeExitPlanInput, MaximizeLayoutContext,
    ORIGIN_TOLERANCE, PlannedWindowWrite, SIZE_TOLERANCE, StandInCoverFlight,
    TransitionInterruption, WindowTileState, accommodates,
    apply_interactive_layout_with_presentation, apply_maximize_exit_placements,
    apply_maximize_layout, apply_settled_layout_with_transitions,
    apply_settled_preview_with_transitions, apply_settled_targets_with_transitions,
    calculate_offscreen_rect, classify_settle_write_axes, constrained_maximize_target_rect,
    cover_transition, evaluate_window_state, evaluate_window_state_with_frame,
    land_transition_window, land_transition_window_off_space, maximize_target_rect,
    maximized_border_rect, plan_maximize_exit_placements, planned_window_write,
    preview_interactive_layout, push_out_rect_for_sibling, rectangles_within_tolerance,
};
pub use layout_presentation::{
    AnimationRoute, CompletionDisposition, InstantPresentation, LandingRequest, LayoutChangeKind,
    LayoutPresentation, PassFacts, PassOrigin, PresentationBegin, PresentationDecision,
    SpaceVisibility, StandInFlight, animation_route,
};
pub use native_anim::{FlightIntent, FlightPhase, FlightState, NativeAnim};
pub use observation::{
    FOCUS_CHANGE_DEBOUNCE, PointerEventObserving, StageManagerObservation, StageManagerObserving,
    SystemEvent, SystemEventObserving, WindowFactChange, WindowObservationFailure, WindowObserving,
};
pub use overlay::{
    InteractionPresenting, PointerCursor, RAIL_FADE_LOCATIONS, SplitDividerState, SplitHandleDelta,
    SplitHandleDrag, SplitHandlePlacement, divider_line_thickness, divider_pill_length,
    divider_rect, divider_thickness, seam_gap, split_handle_at, split_handle_placements,
};
pub use pointer::{PointerEvent, PointerOrigin};
pub use presentation::{
    BACKDROP_MAXIMIZED_BORDER_WIDTH, BackdropColor, FRAME_ANIMATION_DEFAULT_HZ,
    FRAME_ANIMATION_GUARD_MARGIN, FRAME_RATE_MAX_HZ, FRAME_RATE_MIN_HZ, FrameAnimationSpec,
    InteractionPresentationSpec, PresentationColor, REFRESH_RATE_SANITY_MAX_HZ,
    SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY, SPLIT_DIVIDER_EXIT_DELAY,
    SlotDragHandlePresentationSpec, SlotDragLiftSpec, SplitDividerPresentationSpec, ease_out_cubic,
    frame_write_axes, frame_write_budget, frame_write_operations, interpolate_frame,
    is_layout_animation_enabled, landing_write_axes, sane_refresh_rate_hz,
};
pub use restore::{
    ParallelRestoreService, RESCUE_SIZE, RESTORE_ATTEMPTS, RESTORE_DEADLINE,
    RESTORE_ENUMERATION_ATTEMPTS, RESTORE_MAX_PARALLEL_APPS, RESTORE_SETTLE, RESTORE_SIZE,
    RescueOutcome, RescueSummary, RestoreGroup, RestoreService, centered, frame_is_visible,
    group_windows_by_pid, is_offscreen, reanchored_park_frame,
};
pub use rules::{
    FactValue, MAX_TITLE_REGEX_LEN, RuleAction, RuleApplication, RuleDecision, RuleDecisionLedger,
    RuleEvaluation, RuleFacts, RuleMatch, RuleRef, RuleSet, RuleSpaceTarget, TitlePattern,
    TitlePatternError, WindowRule, rule_facts_for_live_window,
};
pub use slat_core::{
    ContainerId, ContainerIdParseError, ContainerMoveOutcome, CreateSpaceOutcome,
    DestroySpaceOutcome, DestroySpaceTarget, DisplayFocusOutcome, DisplayId, DisplayInfo,
    DisplayTarget, LogicalWindowId, MoveSpaceOutcome, MoveSpaceTarget, NodeId, OwnedDisplay,
    OwnerRule, Point, ProcessId, Rect, ResolvedSpaceTarget, Size, SpaceId, SpaceInfo, SpaceStep,
    SpaceSwitchCommandOutcome, SpaceSwitchOutcome, SpaceTarget, SpaceType, SurfaceId, WindowId,
    WindowLayer, active_display, adjacent_display, adjacent_space, adjacent_space_with_wrap,
    current_space_is_fullscreen, focus_display, geometry_hint_display, owned_current_space,
    owner_display, owner_display_for_any, owner_display_for_any_with_rule, owner_display_with_rule,
    plan_destroy_space, plan_move_space, resolve_display_target, resolve_space_target,
    resolve_space_target_from, space_at_index, space_is_fullscreen, space_strip_ordinal,
    visible_space_for_window,
};
pub use slat_platform_api::{BackdropState, ToastLevel, ToastText};
pub use slat_platform_api::{
    Capture, CaptureFailure, ControlAvailability, RgbaPixels, StandInControl, StandInControlAction,
    StandInControlCapabilities, StandInControlState, StandInControlsPresentation, WindowScreenshot,
};
pub use slat_platform_api::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
    DisplayAndSpaceReading, FrontmostApplication, LiveWindowRead, OffSpaceWindowFacts,
    PermissionReading, PermissionStatus, PointerReading, PointerWriting, Reach, ReadError,
    RecentWindowSnapshot, SpaceSwitching, WindowControlState, WindowFact, WindowFactAge,
    WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError, WindowWriting,
    WriteAxes, WriteIntent, WriteKind,
};
pub use slot_drag::{
    SlotDragContext, SlotDragHandlePlacement, SlotDragState, SlotDragTarget, SlotDragWindowRect,
    hovered_tiled_window, visible_rect_difference,
};
pub use standin::{
    ProxyFacts, ProxyInventory, SnapshotTarget, StandIn, StandInContent, StandInLanding,
    StandInLandingFacts, StandInMode, StandInPresenter, StandInWrite, stand_in_landing,
    stand_in_write_from_layout_status,
};
pub use tree::{ContainerNode, ContainerTree, SplitOrientation};
pub use window::{
    LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowLimitsAvailability,
    WindowSnapshot, contains_point, fill_missing_sizes,
};
