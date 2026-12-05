use super::{
    DirectionalHotkeyOutcome, EchoDecision, EchoLedger, EngineHost, EngineHostDependencies,
    EngineUiPorts, FOCUS_READ_RETRY_LIMIT, GracefulRestoreRunner, INVISIBLE_AX_FOCUS_MESSAGE,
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
mod control;
mod display;
mod drag;
mod dump;
mod floating;
mod focus;
mod fullscreen;
mod handle;
mod hover;
mod hover_follow;
mod maximize;
mod membership;
mod misc;
mod park;
mod reconcile;
mod rules;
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
pub(crate) use handle::*;
pub(crate) use space_5::*;
pub(crate) use transition_8::*;
pub(crate) use writes_2::*;
