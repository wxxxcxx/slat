#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Pure Spool domain types, engine commands, and capability ports.

#![forbid(unsafe_code)]

mod backdrop;
mod capture;
mod chain;
mod config;
mod display;
mod engine;
mod floating;
mod floating_geometry;
mod focus;
mod geometry;
mod ids;
mod keybinding;
mod known_spaces;
mod layout;
mod layout_presentation;
mod native_anim;
mod navigation;
mod observation;
mod overlay;
mod pointer;
mod ports;
mod presentation;
mod reconcile;
mod restore;
mod rules;
mod slot_drag;
mod space_lifecycle;
mod standin;
mod standin_controls;
mod tree;
mod window;

pub use backdrop::{
    BackdropCandidates, BackdropPresenting, BackdropRouting, BackdropSurface, BackdropSurfaceKey,
    backdrop_surfaces, route_backdrop_surfaces, surface_window,
};
pub use capture::{Capture, CaptureFailure, RgbaPixels, WindowScreenshot};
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
pub use display::{
    DisplayInfo, OwnedDisplay, OwnerRule, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome,
    current_space_is_fullscreen, geometry_hint_display, owned_current_space, owner_display,
    owner_display_for_any, owner_display_for_any_with_rule, owner_display_with_rule,
    space_is_fullscreen, visible_space_for_window,
};
pub use engine::{
    CloseWindowOutcome, ContainerSwapOutcome, ContainerSwapRejection, EngineCommand,
    EngineCommandResult, EngineFacts, FullscreenOutcome, MaximizeOutcome, PauseReason,
    QuitAppOutcome,
};
pub use floating::{
    FloatingLayer, MaximizeWindowDisposition, WindowClass, WindowClassifier, WindowFacts,
    is_non_standard_window, maximize_window_disposition,
};
pub use floating_geometry::{
    FloatingGeometry, FloatingMoveOutcome, GeometryOutcome, MOVE_STEP, RESIZE_STEP,
    SETTLE_POLL_INTERVAL_MILLIS, SETTLE_TIMEOUT_MILLIS,
};
pub use focus::{FocusCommand, FocusDirection, FocusOwner, container_under_point, needs_placement};
pub use geometry::{Point, Rect, Size};
pub use ids::{
    ContainerId, ContainerIdParseError, DisplayId, LogicalWindowId, NodeId, ProcessId, SpaceId,
    SpaceType, SurfaceId, WindowId, WindowLayer,
};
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
    LAYOUT_TRANSITION_ECHO_EXEMPTION, LayoutEffect, LayoutMemory, LayoutPassReport,
    LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus, MaximizeExitPlacement,
    MaximizeLayoutContext, ORIGIN_TOLERANCE, PlannedWindowWrite, SIZE_TOLERANCE,
    StandInCoverFlight, TransitionInterruption, TransitionKind, WindowTileState, accommodates,
    apply_interactive_layout_with_presentation, apply_maximize_exit_placements,
    apply_maximize_layout, apply_settled_layout_with_transitions,
    apply_settled_preview_with_transitions, calculate_offscreen_rect, classify_settle_write_axes,
    constrained_maximize_target_rect, cover_transition, evaluate_window_state,
    evaluate_window_state_with_frame, land_transition_window, land_transition_window_off_space,
    maximize_target_rect, maximized_border_rect, planned_window_write, preview_interactive_layout,
    push_out_rect_for_sibling, rectangles_within_tolerance,
};
pub use layout_presentation::{
    AnimationRoute, AnimationTick, CompletionDisposition, InstantPresentation, LayoutChangeKind,
    LayoutPresentation, PassFacts, PassOrigin, PresentationBegin, PresentationDecision,
    SpaceVisibility, StandInFlight, animation_route,
};
pub use native_anim::{FlightIntent, FlightPhase, FlightState, NativeAnim};
pub use navigation::{
    ContainerMoveOutcome, DisplayFocusOutcome, DisplayTarget, ResolvedSpaceTarget, SpaceStep,
    SpaceTarget, active_display, adjacent_display, adjacent_space, adjacent_space_with_wrap,
    focus_display, resolve_display_target, resolve_space_target, resolve_space_target_from,
    space_at_index, space_strip_ordinal,
};
pub use observation::{
    FOCUS_CHANGE_DEBOUNCE, PointerEventObserving, StageManagerObservation, StageManagerObserving,
    SystemEvent, SystemEventObserving, WindowFactChange, WindowObservationFailure, WindowObserving,
};
pub use overlay::{
    InteractionPresenting, PointerCursor, RAIL_FADE_LOCATIONS, SplitDividerHover,
    SplitDividerState, SplitHandleDelta, SplitHandleDrag, SplitHandlePlacement,
    divider_line_thickness, divider_pill_length, divider_rect, divider_thickness, seam_gap,
    split_handle_at, split_handle_placements,
};
pub use pointer::{PointerEvent, PointerOrigin};
pub use ports::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
    DisplayAndSpaceReading, FrontmostApplication, LiveWindowRead, OffSpaceWindowFacts,
    PermissionReading, PermissionStatus, PointerReading, PointerWriting, Reach, ReadError,
    RecentWindowSnapshot, SpaceSwitching, WindowControlState, WindowFact, WindowFactAge,
    WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError, WindowWriting,
    WriteAxes, WriteIntent, WriteKind,
};
pub use presentation::{
    BACKDROP_BACKGROUND_ALPHA, BACKDROP_BAND_WINDOW_LEVEL, BACKDROP_FOCUSED_BACKGROUND_ALPHA,
    BACKDROP_FOCUSED_BORDER_ALPHA, BACKDROP_FOCUSED_BORDER_WIDTH,
    BACKDROP_FOCUSED_TRANSITION_DURATION_MS, BACKDROP_MAXIMIZED_BORDER_ALPHA,
    BACKDROP_MAXIMIZED_BORDER_WIDTH, BACKDROP_MAXIMIZED_GLOW_OPACITY,
    BACKDROP_MAXIMIZED_GLOW_RADIUS, BAND_VEIL_PLATEAU_TRANSITION, BackdropColor,
    BackdropOverlayPaint, BackdropPaint, BackdropPresentationSpec, BackdropState,
    BackdropStateStyle, BackdropStyle, FRAME_ANIMATION_DEFAULT_HZ, FRAME_ANIMATION_GUARD_MARGIN,
    FRAME_RATE_MAX_HZ, FRAME_RATE_MIN_HZ, FrameAnimationSpec, InteractionPresentationSpec,
    PresentationBlending, PresentationCollectionBehavior, PresentationColor, PresentationMaterial,
    PresentationState, PresentationWindowLevel, REFRESH_RATE_SANITY_MAX_HZ,
    SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY, SPLIT_DIVIDER_EXIT_DELAY,
    STANDIN_FLIGHT_EASING_CONTROL_POINTS, STANDIN_SHEEN_STOP_COUNT, SWAP_BADGE,
    SlotDragHandlePresentationSpec, SlotDragLiftSpec, SplitDividerPresentationSpec,
    StandInControlsPresentationSpec, StandInPresentationSpec, StandInResidentChromeLayout,
    StandInResidentChromeSpec, StandInSheenStop, SwapBadgePaint, TOAST_APPEAR_DURATION_MS,
    TOAST_BACKGROUND_ALPHA, TOAST_CORNER_RADIUS, TOAST_DETAIL_FONT_SIZE, TOAST_EDGE_INSET,
    TOAST_FADE_DURATION_MS, TOAST_FLOATING, TOAST_FONT_SIZE_RATIO, TOAST_ICON_BADGE_SIZE,
    TOAST_ICON_TEXT_GAP, TOAST_LINE_HEIGHT_RATIO, TOAST_MAX_STACK, TOAST_MAX_WIDTH,
    TOAST_MAXIMIZE_OFF, TOAST_MAXIMIZE_ON, TOAST_MIN_FONT_SIZE, TOAST_MIN_WIDTH, TOAST_PADDING_X,
    TOAST_PADDING_Y, TOAST_REASON_STAGE_MANAGER, TOAST_SHADOW_COLOR, TOAST_SHADOW_OFFSET_Y,
    TOAST_SHADOW_OPACITY, TOAST_SHADOW_RADIUS, TOAST_SHARE_DECIMALS, TOAST_SINGLE_LINE_HEIGHT,
    TOAST_SLIDE_DISTANCE_RATIO, TOAST_SLIDE_TRAVEL, TOAST_STACK_GAP, TOAST_STROKE_COLOR,
    TOAST_STROKE_WIDTH_OFF, TOAST_TILING, TOAST_TILING_OFF, TOAST_TILING_ON, TOAST_TILING_PAUSED,
    TOAST_TITLE_FONT_SIZE, TOAST_TOP_INSET, TOAST_TWO_LINE_HEIGHT, TOAST_WIDTH_RATIO, ToastEasing,
    ToastLevel, ToastPresentationSpec, ToastShadowSpec, ToastStrokeSpec, ToastText,
    ToastWindowPresentationSpec, ease_out_cubic, frame_hz_after, frame_rate_ceiling_hz,
    frame_write_axes, frame_write_budget, frame_write_operations, interpolate_frame,
    is_layout_animation_enabled, landing_write_axes, sane_refresh_rate_hz,
    standin_resident_chrome_layout,
};
pub use reconcile::{
    DirtyMark, DirtyReason, ManualReconcileOutcome, ReconcileGate, ReconcileScheduler,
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
    TitlePatternError, WindowRule,
};
pub use slot_drag::{
    SlotDragContext, SlotDragHandlePlacement, SlotDragState, SlotDragTarget, SlotDragWindowRect,
    hovered_tiled_window, visible_rect_difference,
};
pub use space_lifecycle::{
    CreateSpaceOutcome, DestroySpaceOutcome, DestroySpaceTarget, MoveSpaceOutcome, MoveSpaceTarget,
    plan_destroy_space, plan_move_space,
};
pub use standin::{
    ProxyFacts, ProxyInventory, SnapshotTarget, StandIn, StandInContent, StandInLanding,
    StandInLandingFacts, StandInMode, StandInPresenter, StandInWrite, stand_in_landing,
};
pub use standin_controls::{
    ControlAvailability, StandInControl, StandInControlAction, StandInControlCapabilities,
    StandInControlClusterLayout, StandInControlState, StandInControlsPresentation,
    standin_control_band, standin_control_cluster, standin_control_plateau_size,
};
pub use tree::{ContainerNode, ContainerTree, SplitOrientation};
pub use window::{
    LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowLimitsAvailability,
    WindowSnapshot, contains_point, fill_missing_sizes,
};
