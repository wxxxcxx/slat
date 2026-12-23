//! Layout transition orchestration on `EngineHost`.
//!
//! `spool_domain::NativeAnim` owns the single stand-in flight table (and
//! implements `LayoutPresentation` + `InterruptibleLayoutPresentation`
//! directly); `layoutTransitionAnimation = false` selects
//! `spool_domain::InstantPresentation` (ADR-0042 decision 3). This module
//! wires layout passes, loop-boundary landings, and proxy-release flights.

use std::collections::{BTreeMap, BTreeSet};

use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DisplayInfo, FrameTransition, LayoutEffect, LayoutPassReport,
    LayoutWindowStatus, LogicalWindowId, PresentationBegin, Rect, SpaceId, WindowWriting,
    WriteIntent,
};

mod host;
mod proxy_release;

pub(super) use super::{EngineDesktop, EngineHost};
