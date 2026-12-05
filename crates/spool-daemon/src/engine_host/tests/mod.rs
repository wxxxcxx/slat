use super::{
    EchoDecision, EchoLedger, EngineHost, EngineHostDependencies, EngineUiPorts,
    FOCUS_READ_RETRY_LIMIT, GracefulRestoreRunner, INVISIBLE_AX_FOCUS_MESSAGE,
    LAYOUT_GEOMETRY_ECHO_BURST, LayoutGeometryEcho, NativePress, WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
};
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use crate::standin_host::{EngineStandIns, ManagedStandIns, SnapshotRuntime};
use spool_domain::SystemEvent;
use spool_domain::{
    BackdropPresenting, BackdropState, BackdropSurface, BackdropSurfaceKey, ContainerSwapOutcome,
    ContainerSwapRejection, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading,
    DisplayFocusOutcome, DisplayId, DisplayInfo, EngineCommand, EngineCommandResult,
    FloatingMoveOutcome, FocusCommand, FocusDirection, FocusOwner, GeometryOutcome,
    InteractionPresenting, KnownSpaceView, KnownSpaces, LayoutConfig, LayoutEffect, LiveWindow,
    ManualReconcileOutcome, PassFacts, PassOrigin, PauseReason, Point, PointerCursor, PointerEvent,
    PointerOrigin, PointerReading, PointerWriting, PresentationBegin, PresentationDecision,
    ProcessId, Reach, ReadError, ReconcileGate, Rect, Rect as DomainRect, RescueOutcome,
    RuleAction, RuleApplication, RuleDecision, RuleMatch, RuleRef, RuleSet, RuleSpaceTarget,
    SlotDragState, SnapshotTarget, SpaceId, SpaceInfo, SpaceSwitchCommandOutcome,
    SpaceSwitchOutcome, SpaceSwitching, SpaceType, SplitOrientation, StageManagerObservation,
    StageManagerObserving, StandIn, StandInContent, StandInControl, StandInControlCapabilities,
    StandInControlMenuPresentation, StandInControlState, StandInControlsPresentation,
    StandInPresenter, TitlePattern, TransitionKind, Window, WindowClass, WindowFactChange,
    WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowObservationFailure,
    WindowObserving, WindowReading, WindowRule, WindowScreenshot, WindowSnapshot,
    WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError, WindowWriting, WriteIntent,
    WriteKind, frame_is_visible, is_offscreen,
};
use spool_testkit::{
    FakePointerInput, FakeStageManager, FakeSystemEvents, RecordingDiagnostics, ScriptedDesktop,
    ScriptedDesktopState, ScriptedScenario, ScriptedWindowWriter,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod support;
use support::*;

mod adopt;
mod commands;
mod commands_2;
mod commands_3;
mod commands_4;
mod commands_5;
mod commands_6;
mod commands_7;
mod commands_8;
mod control;
mod control_2;
mod control_3;
mod control_4;
mod display;
mod display_2;
mod display_3;
mod display_4;
mod drag;
mod drag_2;
mod drag_3;
mod drag_4;
mod drag_5;
mod dump;
mod floating;
mod floating_2;
mod floating_3;
mod focus;
mod focus_2;
mod fullscreen;
mod fullscreen_2;
mod handle;
mod handle_2;
mod handle_3;
mod handle_4;
mod hover;
mod hover_2;
mod hover_3;
mod hover_follow;
mod maximize;
mod maximize_2;
mod maximize_3;
mod maximize_4;
mod maximize_5;
mod maximize_6;
mod membership;
mod membership_2;
mod misc;
mod park;
mod park_2;
mod park_3;
mod park_4;
mod reconcile;
mod reconcile_2;
mod reconcile_3;
mod rules;
mod rules_2;
mod rules_3;
mod rules_4;
mod rules_5;
mod space;
mod space_2;
mod space_3;
mod space_4;
mod space_5;
mod space_6;
mod space_7;
mod stage_manager;
mod standin;
mod standin_2;
mod transition;
mod transition_2;
mod transition_3;
mod transition_4;
mod transition_5;
mod transition_6;
mod transition_7;
mod transition_8;
mod transition_9;
mod writes;
mod writes_2;
mod writes_3;
mod writes_4;
pub(crate) use drag_4::*;
pub(crate) use handle::*;
pub(crate) use rules_2::*;
pub(crate) use space_5::*;
pub(crate) use transition_8::*;
pub(crate) use writes_2::*;
