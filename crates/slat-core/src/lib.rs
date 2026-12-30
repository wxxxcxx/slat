#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Pure window-management domain truth and core state types.
//!
//! `slat-core` carries zero IO, zero clock, zero presentation, and zero platform
//! dependencies. Presentation, capability ports, and transition orchestration
//! live in outer crates that depend unidirectionally on `slat-core`.

#![forbid(unsafe_code)]

mod chain;
mod display;
mod floating;
mod focus;
mod geometry;
mod ids;
mod layout_params;
mod navigation;
mod protocol;
mod rules;
mod space_lifecycle;

pub use chain::{DEFAULT_SLOT_RATIO, SlotProfile, WindowChain, WindowChainEntry};
pub use display::{
    DisplayInfo, OwnedDisplay, OwnerRule, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome,
    current_space_is_fullscreen, geometry_hint_display, owned_current_space, owner_display,
    owner_display_for_any, owner_display_for_any_with_rule, owner_display_with_rule,
    space_is_fullscreen, visible_space_for_window,
};
pub use floating::{CoreFloatingLayer, WindowClass};
pub use focus::{FocusCommand, FocusDirection, FocusOwner, SplitOrientation};
pub use geometry::{Point, Rect, Size, SizeConstraints};
pub use ids::{
    ContainerId, ContainerIdParseError, DisplayId, LogicalWindowId, NodeId, ProcessId, SpaceId,
    SpaceType, SurfaceId, WindowId, WindowLayer,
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
pub use protocol::{
    ChainEdge, CommandKind, CommandOutcome, CommandRejection, CoreCommand, CoreLayoutParams,
    CoreMachine, DEFAULT_CONTAINER_PADDING, DisplaySpaces, Effect, FocusSnapshot, FullscreenAction,
    LayoutRatioAction, Notification, NotificationLevel, WindowFacts, WindowOrigin, WorldFacts,
    compute_placement, compute_slot_rects, directional_chain_neighbour,
    directional_chain_neighbour_with_wrapping,
};
pub use rules::{
    FactValue, MAX_TITLE_REGEX_LEN, RuleAction, RuleApplication, RuleDecision, RuleDecisionLedger,
    RuleEvaluation, RuleFacts, RuleMatch, RuleRef, RuleSet, RuleSpaceTarget, TitlePattern,
    TitlePatternError, WindowRule,
};
pub use space_lifecycle::{
    CreateSpaceOutcome, DestroySpaceOutcome, DestroySpaceTarget, MoveSpaceOutcome, MoveSpaceTarget,
    plan_destroy_space, plan_move_space,
};
