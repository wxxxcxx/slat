use super::action::HotkeyAction;
use crate::legacy::{
    DestroySpaceTarget, DisplayTarget, FocusCommand, FocusDirection, LayoutRatioAction,
    MoveSpaceTarget, SpaceTarget,
};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyCommand {
    Reconcile,
    Focus(FocusCommand),
    ToggleTiling,
    ToggleWindowLayer,
    Quit,
    Swap(FocusDirection),
    SwitchSpace(SpaceTarget),
    MoveContainerToSpace { target: SpaceTarget, follow: bool },
    CreateSpace,
    DestroySpace(DestroySpaceTarget),
    MoveSpace(MoveSpaceTarget),
    FocusDisplay(DisplayTarget),
    MoveContainerToDisplay { target: DisplayTarget, follow: bool },
    InsertFirst,
    InsertLast,
    Maximize,
    EnterFullscreen,
    ExitFullscreen,
    ToggleFullscreen,
    CloseWindow,
    QuitApp,
    LayoutRatio(LayoutRatioAction),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyCommandError(pub String);

impl fmt::Display for HotkeyCommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for HotkeyCommandError {}

impl HotkeyCommand {
    pub const fn action(&self) -> HotkeyAction {
        match self {
            Self::Reconcile => HotkeyAction::Reconcile,
            Self::Focus(FocusCommand::Left) => HotkeyAction::FocusLeft,
            Self::Focus(FocusCommand::Right) => HotkeyAction::FocusRight,
            Self::Focus(FocusCommand::Up) => HotkeyAction::FocusUp,
            Self::Focus(FocusCommand::Down) => HotkeyAction::FocusDown,
            Self::Focus(FocusCommand::Next) => HotkeyAction::FocusNext,
            Self::Focus(FocusCommand::Prev) => HotkeyAction::FocusPrev,
            Self::Focus(FocusCommand::First) => HotkeyAction::FocusFirst,
            Self::Focus(FocusCommand::Last) => HotkeyAction::FocusLast,
            Self::Focus(FocusCommand::Floating) => HotkeyAction::FocusFloating,
            Self::Focus(FocusCommand::Tiling) => HotkeyAction::FocusTiling,
            Self::Focus(FocusCommand::ToggleLayer) => HotkeyAction::FocusOtherLayer,
            Self::ToggleTiling => HotkeyAction::ToggleTiling,
            Self::ToggleWindowLayer => HotkeyAction::ToggleWindowLayer,
            Self::Quit => HotkeyAction::Quit,
            Self::Swap(_) => HotkeyAction::Swap,
            Self::SwitchSpace(_) => HotkeyAction::SwitchSpace,
            Self::MoveContainerToSpace { .. } => HotkeyAction::MoveContainerToSpace,
            Self::CreateSpace => HotkeyAction::CreateSpace,
            Self::DestroySpace(_) => HotkeyAction::DestroySpace,
            Self::MoveSpace(_) => HotkeyAction::MoveSpace,
            Self::FocusDisplay(_) => HotkeyAction::FocusDisplay,
            Self::MoveContainerToDisplay { .. } => HotkeyAction::MoveContainerToDisplay,
            Self::InsertFirst => HotkeyAction::InsertFirst,
            Self::InsertLast => HotkeyAction::InsertLast,
            Self::Maximize => HotkeyAction::Maximize,
            Self::EnterFullscreen => HotkeyAction::EnterFullscreen,
            Self::ExitFullscreen => HotkeyAction::ExitFullscreen,
            Self::ToggleFullscreen => HotkeyAction::ToggleFullscreen,
            Self::CloseWindow => HotkeyAction::CloseWindow,
            Self::QuitApp => HotkeyAction::QuitApp,
            Self::LayoutRatio(LayoutRatioAction::Cycle) => HotkeyAction::LayoutRatioCycle,
            Self::LayoutRatio(LayoutRatioAction::Grow) => HotkeyAction::LayoutRatioGrow,
            Self::LayoutRatio(LayoutRatioAction::Shrink) => HotkeyAction::LayoutRatioShrink,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Reconcile => "reconcile".into(),
            Self::Focus(command) => {
                format!("{} direction={}", self.action().as_str(), command.as_str())
            }
            Self::ToggleTiling => "toggleTiling".into(),
            Self::ToggleWindowLayer => "toggleWindowLayer".into(),
            Self::Quit => "quit".into(),
            Self::Swap(direction) => format!("swap direction={}", direction.as_str()),
            Self::SwitchSpace(target) => format!("switchSpace {}", target_summary(target)),
            Self::MoveContainerToSpace { target, follow } => format!(
                "moveContainerToSpace {}{}",
                target_summary(target),
                if *follow { " follow=true" } else { "" }
            ),
            Self::CreateSpace => "createSpace".into(),
            Self::DestroySpace(target) => match target {
                DestroySpaceTarget::Current => "destroySpace current".into(),
                DestroySpaceTarget::SpaceId(id) => format!("destroySpace spaceId={}", id.0),
                DestroySpaceTarget::Index(index) => format!("destroySpace index={index}"),
            },
            Self::MoveSpace(target) => match target {
                MoveSpaceTarget::Prev => "moveSpace direction=prev".into(),
                MoveSpaceTarget::Next => "moveSpace direction=next".into(),
                MoveSpaceTarget::Index(index) => format!("moveSpace index={index}"),
            },
            Self::FocusDisplay(target) => {
                format!("focusDisplay {}", display_target_summary(target))
            }
            Self::MoveContainerToDisplay { target, follow } => format!(
                "moveContainerToDisplay {}{}",
                display_target_summary(target),
                if *follow { " follow=true" } else { "" }
            ),
            Self::InsertFirst => "insertFirst".into(),
            Self::InsertLast => "insertLast".into(),
            Self::Maximize => "maximize".into(),
            Self::EnterFullscreen => "enterFullscreen".into(),
            Self::ExitFullscreen => "exitFullscreen".into(),
            Self::ToggleFullscreen => "toggleFullscreen".into(),
            Self::CloseWindow => "closeWindow".into(),
            Self::QuitApp => "quitApp".into(),
            Self::LayoutRatio(LayoutRatioAction::Cycle) => "layoutRatioCycle".into(),
            Self::LayoutRatio(LayoutRatioAction::Grow) => "layoutRatioGrow".into(),
            Self::LayoutRatio(LayoutRatioAction::Shrink) => "layoutRatioShrink".into(),
        }
    }
}

fn target_summary(target: &SpaceTarget) -> String {
    match target {
        SpaceTarget::Step(step) => format!("direction={}", step.as_str()),
        SpaceTarget::StepWrap(step) => format!("direction={} wrap=true", step.as_str()),
        SpaceTarget::Id(space) => format!("spaceId={}", space.0),
        SpaceTarget::Index(index) => format!("index={index}"),
    }
}

fn display_target_summary(target: &DisplayTarget) -> String {
    match target {
        DisplayTarget::Direction(direction) => format!("direction={}", direction.as_str()),
        DisplayTarget::Id(display) => format!("displayId={}", display.0),
    }
}
