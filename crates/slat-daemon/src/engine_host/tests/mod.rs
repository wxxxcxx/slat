use super::{
    DirectionalHotkeyOutcome, EngineHost, EngineHostDependencies, EngineUiPorts,
    GracefulRestoreRunner, INVISIBLE_AX_FOCUS_MESSAGE, KnownSpaces, NativePress,
    WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
};
pub(crate) type KnownSpaceView<'a> = slat_core::KnownSpaceView<'a, LayoutEffect, WindowLimits>;
use crate::standin_host::{
    ParkingSuppressionOwner, SnapshotRuntime, StandInHost, StandInHostPorts,
};
use slat_core::{
    FloatingMoveOutcome, GeometryOutcome, LayoutConfig, RescueOutcome, SlotDragState,
    frame_is_visible, is_offscreen,
};
use slat_core::{SplitOrientation, WindowClass};
use slat_engine::{ManualReconcileOutcome, ReconcileGate};
use slat_platform_api::legacy::KnownSpacesExt;
use slat_platform_api::legacy::LayoutMemoryExt;
use slat_platform_api::legacy::SystemEvent;
use slat_platform_api::legacy::{
    BackdropPresenting, BackdropState, BackdropSurface, BackdropSurfaceKey, ContainerSwapOutcome,
    ContainerSwapRejection, CreateSpaceOutcome, DestroySpaceOutcome, DestroySpaceTarget,
    DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading, DisplayFocusOutcome, DisplayId,
    DisplayInfo, EngineCommand, EngineCommandResult, FocusCommand, FocusDirection, FocusOwner,
    InteractionPresenting, LayoutEffect, LiveWindow, MoveSpaceOutcome, MoveSpaceTarget, PassFacts,
    PassOrigin, PauseReason, Point, PointerCursor, PointerEvent, PointerOrigin, PointerReading,
    PointerWriting, PresentationBegin, PresentationDecision, ProcessId, Reach, ReadError, Rect,
    Rect as DomainRect, RuleAction, RuleApplication, RuleDecision, RuleMatch, RuleRef, RuleSet,
    RuleSpaceTarget, SlotDragStateExt, SnapshotTarget, SpaceId, SpaceInfo,
    SpaceSwitchCommandOutcome, SpaceSwitchOutcome, SpaceSwitching, SpaceType,
    StageManagerObservation, StageManagerObserving, StandIn, StandInContent, StandInControl,
    StandInControlCapabilities, StandInControlState, StandInControlsPresentation, StandInPresenter,
    TitlePattern, Window, WindowFactChange, WindowFilterOptions, WindowId, WindowLayer,
    WindowLimits, WindowObservationFailure, WindowObserving, WindowReading, WindowRule,
    WindowScreenshot, WindowSnapshot, WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError,
    WindowWriting, WriteIntent, WriteKind,
};
use slat_platform_api::{ResizeCompletion, SnapshotWorkerEvent};
use slat_testkit::{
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
mod desired_ledger;
mod display;
mod drag;
mod dump;
mod engine_writes;
mod floating;
mod focus;
mod frame_animator;
mod frame_animator_degradation;
mod frame_animator_stand_in;
mod frame_animator_suppression;
mod fullscreen;
mod handle;
mod hover;
mod hover_follow;
mod liveness;
mod maximize;
mod membership;
mod misc;
mod native_tabs;
mod park;
mod reconcile;
mod rules;
mod single_tick;
mod space;
mod stage_manager;
mod standin;
mod transition;
mod window_actions;
mod world_facts;
mod writes;
pub(crate) use handle::*;
pub(crate) use transition::fakes::native_anim_tracer;
