#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Pure window-management domain truth and core state types.
//!
//! `slat-core` carries zero IO, zero clock, zero presentation, and zero platform
//! dependencies. Presentation, capability ports, and transition orchestration
//! live in outer crates that depend unidirectionally on `slat-core`.

#![forbid(unsafe_code)]

mod chain;
mod color;
mod config;
mod display;
mod floating;
mod floating_classifier;
mod floating_geometry;
mod focus;
mod geometry;
mod ids;
mod key_modifiers;
mod keybinding;
mod known_spaces;
mod layout_memory;
mod layout_params;
mod navigation;
mod placement;
mod protocol;
mod restore;
mod rules;
mod slot_drag;
mod space_lifecycle;
mod space_switch;
mod tree;

pub use chain::{
    DEFAULT_SLOT_RATIO, SlotProfile, WindowChain, WindowChainEntry, spine_leaf_id,
    spine_slot_for_split_id, spine_split_id, spine_split_orientation, spine_tree,
};
pub use color::{BackdropColor, PresentationColor};
pub use config::{
    BackdropConfig, BackdropStateConfig, LAYOUT_TRANSITION_DURATION_DEFAULT_MS,
    LAYOUT_TRANSITION_DURATION_MAX_MS, LayoutConfig, OffscreenCorner,
    SPACE_STRETCH_DURATION_MAX_MS, SPACE_SWITCH_ANIMATION_DEFAULT,
    SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS, STANDIN_FADE_OUT_DURATION_DEFAULT_MS,
    STANDIN_FADE_OUT_DURATION_MAX_MS, StandInControlsConfig, TOAST_DEFAULT_DURATION_MS,
    ToastConfig, ToastPosition, ToastStrokeConfig,
};
pub use display::{
    DisplayInfo, OwnedDisplay, OwnerRule, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome,
    current_space_is_fullscreen, geometry_hint_display, owned_current_space, owner_display,
    owner_display_for_any, owner_display_for_any_with_rule, owner_display_with_rule,
    space_is_fullscreen, visible_space_for_window,
};
pub use floating::{CoreFloatingLayer, WindowClass};
pub use floating_classifier::{
    DIALOG_SUBROLE, FloatingClassificationCache, MaximizeWindowDisposition, OPEN_PANEL_IDENTIFIER,
    SAVE_PANEL_IDENTIFIER, STANDARD_WINDOW_SUBROLE, SYSTEM_DIALOG_SUBROLE,
    WindowClassificationFacts, WindowClassifier,
};
pub use floating_geometry::{
    FloatingGeometry, FloatingMoveOutcome, GeometryOutcome, MOVE_STEP, RESIZE_STEP,
    SETTLE_POLL_INTERVAL_MILLIS, SETTLE_TIMEOUT_MILLIS,
};
pub use focus::{FocusCommand, FocusDirection, FocusOwner, SplitOrientation};
pub use geometry::{Point, Rect, Size, SizeConstraints, calculate_offscreen_rect};
pub use ids::{
    ContainerId, ContainerIdParseError, DisplayId, LogicalWindowId, NodeId, ProcessId, SpaceId,
    SpaceType, SurfaceId, WindowId, WindowLayer,
};
pub use key_modifiers::KeyModifiers;
pub use keybinding::{
    HotkeyAction, HotkeyCommand, HotkeyCommandError, KeyBinding, KeyBindingTable, KeyChord,
    KeyChordError,
};
pub use known_spaces::{
    ActiveSpaceOutcome, ContainerSpaceMoveOutcome, ContainerSpaceMoveRejection,
    ContainerSwapOutcome, ContainerSwapRejection, FocusOutcome, KnownSpaceState,
    KnownSpaceSwitchOutcome, KnownSpaceView, KnownSpaces, LiveWindowReconcileOutcome, MaximizeExit,
    MaximizeLayer, MaximizeState, MonocleDecision, MonocleFocusFact, ReconcileWindow,
    ReconcileWindowFacts, SlotProfileEditOutcome, SpaceCreationOutcome, WindowInsertError,
    monocle_decision,
};
pub use layout_memory::{
    CLAMPED_RETRY_LIMIT, LayoutMemory, LayoutRecord, LayoutWindowFacts, MismatchProgress,
    layout_in_place,
};
pub use layout_params::{
    DEFAULT_RATIO_PRESETS, DEFAULT_RATIO_STEP, FocusWrapping, LayoutPadding, RATIO_SHARE_MAX,
    RATIO_SHARE_MIN,
};
pub use navigation::{
    ContainerMoveOutcome, DisplayFocusOutcome, DisplayTarget, ResolvedSpaceTarget, SpaceStep,
    SpaceTarget, active_display, adjacent_display, adjacent_space, adjacent_space_with_wrap,
    focus_display, resolve_display_target, resolve_space_target, resolve_space_target_from,
    space_at_index, space_strip_ordinal,
};
pub use placement::{
    ORIGIN_TOLERANCE, PlacementOutcome, SIZE_TOLERANCE, evaluate_placement,
    rectangles_within_tolerance,
};
pub use protocol::{
    ChainEdge, CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreLayoutParams,
    CoreMachine, DEFAULT_CONTAINER_PADDING, DisplaySpaces, Effect, FocusSnapshot, FullscreenAction,
    LayoutRatioAction, Notification, NotificationLevel, WindowFacts, WindowOrigin, WorldFacts,
    compute_placement, compute_slot_rects, directional_chain_neighbour,
    directional_chain_neighbour_with_wrapping,
};
pub use restore::{
    RESCUE_SIZE, RESTORE_ATTEMPTS, RESTORE_DEADLINE, RESTORE_ENUMERATION_ATTEMPTS,
    RESTORE_MAX_PARALLEL_APPS, RESTORE_SETTLE, RESTORE_SIZE, RescueOutcome, RescueSummary,
    RestoreGroup, centered, frame_is_visible, group_windows_by_pid, is_offscreen,
    reanchored_park_frame,
};
pub use rules::{
    FactValue, MAX_TITLE_REGEX_LEN, RuleAction, RuleApplication, RuleDecision, RuleDecisionLedger,
    RuleEvaluation, RuleFacts, RuleMatch, RuleRef, RuleSet, RuleSpaceTarget, TitlePattern,
    TitlePatternError, WindowRule,
};
pub use slot_drag::{
    SlotDragContext, SlotDragHandleGeometry, SlotDragState, SlotDragTarget, SlotDragWindowRect,
    handle_rect, source_slot_placement,
};
pub use space_lifecycle::{
    CreateSpaceOutcome, DestroySpaceOutcome, DestroySpaceTarget, MoveSpaceOutcome, MoveSpaceTarget,
    plan_destroy_space, plan_move_space,
};
pub use space_switch::SpaceSwitchAnimation;
pub use tree::{ContainerNode, ContainerTree};
