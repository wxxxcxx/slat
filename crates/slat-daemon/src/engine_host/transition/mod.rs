//! Layout transition orchestration on `EngineHost`.
//!
//! `slat_platform_api::legacy::NativeAnim` owns the single stand-in flight table (and
//! implements `LayoutPresentation` + `InterruptibleLayoutPresentation`
//! directly); `layoutTransitionAnimation = false` selects
//! `slat_platform_api::legacy::InstantPresentation` (ADR-0042 decision 3). This module
//! wires layout passes, loop-boundary landings, and proxy-release flights.

use std::collections::{BTreeMap, BTreeSet};

use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DisplayInfo, LayoutEffect, LayoutPassReport, LogicalWindowId,
    PresentationBegin, Rect, SpaceId, WindowWriting, WriteIntent,
};

mod host;
mod proxy_release;

pub(super) use super::{EngineDesktop, EngineHost};
