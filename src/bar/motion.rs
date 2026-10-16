use std::time::Instant;

use super::layout::{BarLayout, ItemKind, NotchSplit, PlacedItem, Rect};
use super::model::PresentationKey;

// Shared by Space resizing, deck movement and selection. No overshoot at clip edges.
/// Shared by Bar content motion and the panel's own collapse animation, so the
/// two never disagree about how long a Bar transition takes.
pub const DURATION: f64 = 0.24;

#[derive(Clone, Debug, PartialEq)]
pub struct VisualItem {
    pub item: PlacedItem,
    pub opacity: f64,
    pub emphasis: f64,
    pub deck: f64,
}

impl VisualItem {
    pub fn icon_decoration_opacity(&self) -> f64 {
        if matches!(
            self.item.kind,
            ItemKind::Window {
                collapsed: true,
                ..
            }
        ) {
            0.0
        } else {
            self.deck * self.opacity
        }
    }

    pub fn space_id(&self) -> u64 {
        match self.item.kind {
            ItemKind::Space { space_id, .. }
            | ItemKind::Window { space_id, .. }
            | ItemKind::Label { space_id, .. }
            | ItemKind::Placeholder { space_id }
            | ItemKind::Focus { space_id }
            | ItemKind::ColumnDrop { space_id, .. } => space_id,
        }
    }

    /// What makes two painted icons the same icon across frames.
    ///
    /// A window is identified by its stable presentation key, never by the
    /// native id its commands target: a Space handover swaps the native id on
    /// the same window, and matching on it would read as one icon leaving and
    /// another arriving.
    pub(crate) fn key(&self) -> (u64, u8, Option<PresentationKey>) {
        let (kind, id) = match self.item.kind {
            ItemKind::Space { .. } => (0, None),
            ItemKind::Window { key, .. } => (1, Some(key)),
            ItemKind::Label { .. } => (2, None),
            ItemKind::Placeholder { .. } => (3, None),
            ItemKind::Focus { .. } => (4, None),
            ItemKind::ColumnDrop { .. } => unreachable!("drop targets are not painted"),
        };
        (self.space_id(), kind, id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Presentation {
    pub width: f64,
    pub height: f64,
    pub content_left: f64,
    /// Where the fixed toolbar buttons sit in the presented frame.
    pub toolbar_origin: f64,
    pub split: Option<NotchSplit>,
    pub items: Vec<VisualItem>,
}

impl Presentation {
    fn from_layout(layout: &BarLayout) -> Self {
        Self {
            width: layout.width,
            height: layout.height,
            content_left: layout.content_left,
            toolbar_origin: layout.toolbar_origin,
            split: layout.split.clone(),
            items: layout
                .items
                .iter()
                .filter(|item| !matches!(item.kind, ItemKind::ColumnDrop { .. }))
                .map(|item| VisualItem {
                    emphasis: match item.kind {
                        ItemKind::Space { focused: true, .. } => 1.0,
                        ItemKind::Space { visible: true, .. } => 0.75,
                        _ => 0.0,
                    },
                    deck: f64::from(matches!(
                        item.kind,
                        ItemKind::Window {
                            collapsed: true,
                            ..
                        } | ItemKind::Window { stacked: true, .. }
                    )),
                    item: item.clone(),
                    opacity: 1.0,
                })
                .collect(),
        }
    }

    pub fn space_rect(&self, space_id: u64) -> Option<Rect> {
        self.items.iter().find_map(|visual| match visual.item.kind {
            ItemKind::Space { space_id: id, .. } if id == space_id => Some(visual.item.rect),
            _ => None,
        })
    }

    pub fn viewport(&self, space_id: u64) -> Rect {
        let lane = self.split.as_ref().map_or(
            Rect {
                x: self.content_left,
                width: (self.width - self.content_left).max(0.0),
                height: self.height,
                ..Rect::default()
            },
            |split| split.viewport(space_id, self.width, self.height, self.content_left),
        );
        self.space_rect(space_id)
            .unwrap_or_default()
            .intersection(lane)
    }

    /// Whether a point falls on the Space strip rather than the fixed toolbar
    /// or the notch spacer. Spaces scroll inside their own slots now, so this
    /// is only a validity test for gestures.
    #[must_use]
    pub fn over_space_strip(&self, point: (f64, f64)) -> bool {
        if point.0 < self.content_left
            || point.0 > self.width
            || point.1 < 0.0
            || point.1 > self.height
        {
            return false;
        }
        match &self.split {
            Some(split) => point.0 < split.gap.x || point.0 > split.gap.x + split.gap.width,
            None => true,
        }
    }

    // Use current command semantics with presented geometry. Fading-out windows
    // that no longer belong to the target layout can never receive an action.
    pub fn interaction_layout(&self, target: &BarLayout) -> BarLayout {
        let mut layout = target.clone();
        layout.width = self.width;
        layout.height = self.height;
        layout.content_left = self.content_left;
        layout.toolbar_origin = self.toolbar_origin;
        layout.split.clone_from(&self.split);
        for item in &mut layout.items {
            if let ItemKind::ColumnDrop {
                space_id,
                anchor_window_id,
                ..
            } = item.kind
            {
                let original = target.items.iter().find(|item| matches!(item.kind, ItemKind::Window { window_id, space_id: id, .. } if window_id == anchor_window_id && id == space_id));
                let presented = self.items.iter().find(|visual| visual.opacity > 0.1 && matches!(visual.item.kind, ItemKind::Window { window_id, space_id: id, .. } if window_id == anchor_window_id && id == space_id));
                if let Some((original, anchor)) = original.zip(presented) {
                    let rect = anchor.item.rect;
                    let space = self.viewport(space_id);
                    let scale = rect.width / original.rect.width.max(1.0);
                    item.rect = Rect {
                        x: rect.x + (item.rect.x - original.rect.x) * scale,
                        y: space.y,
                        width: item.rect.width * scale,
                        height: space.height,
                    }
                    .intersection(space);
                } else {
                    item.rect = Rect::default();
                }
                continue;
            }
            let key = VisualItem {
                item: item.clone(),
                opacity: 1.0,
                emphasis: 0.0,
                deck: 0.0,
            };
            if let Some(visual) = self
                .items
                .iter()
                .find(|visual| visual.opacity > 0.1 && visual.key() == key.key())
            {
                item.rect = visual
                    .item
                    .rect
                    .intersection(self.viewport(visual.space_id()));
            } else {
                item.rect = Rect::default();
            }
        }
        layout
    }
}

#[derive(Debug)]
pub struct BarMotion {
    from: Presentation,
    target: Presentation,
    pub presented: Presentation,
    started: Instant,
    active: bool,
}

impl BarMotion {
    pub fn new(layout: &BarLayout, now: Instant) -> Self {
        let presented = Presentation::from_layout(layout);
        Self {
            from: presented.clone(),
            target: presented.clone(),
            presented,
            started: now,
            active: false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn retarget(&mut self, layout: &BarLayout, now: Instant) {
        let target = Presentation::from_layout(layout);
        if self.target == target {
            return;
        }
        // Native toolbar controls and the menu-bar height update immediately.
        // Their clip region must not lag behind a configuration/display change.
        // A rebalanced Space relocates immediately instead of crossing the camera.
        //
        // The toolbar lane's *width* is what must not lag, not the strip's
        // absolute position: the toolbar leads a centred group, so that
        // position also moves when the group merely re-centres, and that has to
        // animate rather than jump.
        let lane = |frame: &Presentation| frame.content_left - frame.toolbar_origin;
        if (lane(&self.target) - lane(&target)).abs() > f64::EPSILON
            || (self.target.height - target.height).abs() > f64::EPSILON
            || self.target.split != target.split
        {
            let before = std::mem::replace(&mut self.presented, target.clone());
            self.from = target.clone();
            self.target = target;
            self.active = false;
            trace_presentation("retarget_immediate", &self.presented, &before, &self.target);
            return;
        }
        // Only geometry, opacity, emphasis and deck animate. A target that
        // differs from the frame on screen in nothing else — a Space handover
        // rebinding an icon's native id, a retitled window — presents at once,
        // with no transition to run and nothing to fade. Comparing against the
        // *presented* frame keeps an interrupted transition honest: a frame
        // that already looks like the target really is the target.
        if same_animation(&self.presented, &target) {
            let before = std::mem::replace(&mut self.presented, target.clone());
            self.from = target.clone();
            self.target = target;
            self.active = false;
            trace_presentation("retarget_no_motion", &self.presented, &before, &self.target);
            return;
        }
        // Retarget from the last frame actually submitted, including unfinished fades.
        self.from = self.presented.clone();
        self.target = target;
        self.started = now;
        self.active = true;
        trace_presentation("retarget", &self.presented, &self.from, &self.target);
    }

    pub fn advance(&mut self, now: Instant) -> bool {
        if !self.active {
            return false;
        }
        let elapsed = now.saturating_duration_since(self.started).as_secs_f64() / DURATION;
        if elapsed >= 1.0 {
            self.presented = self.target.clone();
            self.active = false;
            trace_presentation("settled", &self.presented, &self.from, &self.target);
            return true;
        }
        let t = 1.0 - (1.0 - elapsed).powi(3);
        let mut items = Vec::new();
        for old in &self.from.items {
            if self
                .target
                .items
                .iter()
                .any(|target| target.key() == old.key())
                || self.target.space_rect(old.space_id()).is_none()
            {
                continue;
            }
            let mut end = old.clone();
            end.opacity = 0.0;
            end.item.rect = entry_rect(old, &self.target);
            items.push(interpolate(old, &end, t));
        }
        for target in &self.target.items {
            let old = self.from.items.iter().find(|old| old.key() == target.key());
            let mut start = target.clone();
            if old.is_none() {
                start.opacity = 0.0;
                start.item.rect = entry_rect(target, &self.from);
            }
            items.push(interpolate(old.unwrap_or(&start), target, t));
        }
        self.presented = Presentation {
            width: lerp(self.from.width, self.target.width, t),
            height: lerp(self.from.height, self.target.height, t),
            content_left: lerp(self.from.content_left, self.target.content_left, t),
            toolbar_origin: lerp(self.from.toolbar_origin, self.target.toolbar_origin, t),
            split: self.target.split.clone(),
            items,
        };
        trace_presentation("tick", &self.presented, &self.from, &self.target);
        true
    }
}

/// Whether two frames would paint the same thing.
///
/// Everything a frame can animate — the panel's own geometry and each icon's
/// rect, opacity, emphasis and deck — has to match. Everything else a frame
/// carries is metadata the next frame adopts immediately: the native id a
/// command targets, the bundle id, the title. A window whose native surface was
/// handed over is the same window on the Bar, so it must not be presented as one
/// icon leaving and another arriving.
fn same_animation(from: &Presentation, to: &Presentation) -> bool {
    if !same(from.width, to.width)
        || !same(from.height, to.height)
        || !same(from.content_left, to.content_left)
        || !same(from.toolbar_origin, to.toolbar_origin)
        || from.split != to.split
        || from.items.len() != to.items.len()
    {
        return false;
    }
    to.items.iter().all(|target| {
        from.items
            .iter()
            .find(|painted| painted.key() == target.key())
            .is_some_and(|painted| {
                same(painted.item.rect.x, target.item.rect.x)
                    && same(painted.item.rect.y, target.item.rect.y)
                    && same(painted.item.rect.width, target.item.rect.width)
                    && same(painted.item.rect.height, target.item.rect.height)
                    && same(painted.opacity, target.opacity)
                    && same(painted.emphasis, target.emphasis)
                    && same(painted.deck, target.deck)
            })
    })
}

/// The repo's comparison for two values that are expected to be the same
/// computation's result, so only a real difference counts.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= f64::EPSILON
}

/// The tracing target an acceptance run enables to watch presentation identity.
///
/// A Space handover is visibly undecidable from the outside: the same icon has
/// to keep its key while its native id changes. This names each retarget and
/// each animated frame with the key, native id, rect and opacity of every icon,
/// so a real-machine run can tell a zero-delta rebind from a ghost.
const PRESENTATION_DIAGNOSTICS: &str = "spool::presentation_diagnostics";

fn trace_presentation(
    event: &'static str,
    painted: &Presentation,
    from: &Presentation,
    target: &Presentation,
) {
    if !tracing::enabled!(target: PRESENTATION_DIAGNOSTICS, tracing::Level::DEBUG) {
        return;
    }
    let items = painted
        .items
        .iter()
        .map(|visual| {
            (
                visual.key(),
                match visual.item.kind {
                    ItemKind::Window { window_id, .. } => Some(window_id),
                    _ => None,
                },
                visual.item.rect,
                visual.opacity,
            )
        })
        .collect::<Vec<_>>();
    let entered = target.items.len().saturating_sub(
        from.items
            .iter()
            .filter(|old| target.items.iter().any(|new| new.key() == old.key()))
            .count(),
    );
    let left = from.items.len().saturating_sub(
        target
            .items
            .iter()
            .filter(|new| from.items.iter().any(|old| old.key() == new.key()))
            .count(),
    );
    tracing::debug!(
        target: PRESENTATION_DIAGNOSTICS,
        event,
        entered,
        left,
        items = ?items,
        "bar_presentation"
    );
}

fn entry_rect(item: &VisualItem, frame: &Presentation) -> Rect {
    if matches!(item.item.kind, ItemKind::Window { .. })
        && let Some(anchor) = frame.items.iter().rev().find(|other| {
            other.space_id() == item.space_id()
                && matches!(other.item.kind, ItemKind::Window { .. })
        })
    {
        return Rect {
            x: anchor.item.rect.x,
            ..item.item.rect
        };
    }
    item.item.rect
}

/// The Bar's ease-out. `t` is normalised elapsed time in `0..=1`.
#[must_use]
pub fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

pub(crate) fn lerp(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

fn interpolate(from: &VisualItem, to: &VisualItem, t: f64) -> VisualItem {
    let a = from.item.rect;
    let b = to.item.rect;
    let mut item = to.item.clone();
    item.rect = Rect {
        x: lerp(a.x, b.x, t),
        y: lerp(a.y, b.y, t),
        width: lerp(a.width, b.width, t),
        height: lerp(a.height, b.height, t),
    };
    VisualItem {
        item,
        opacity: lerp(from.opacity, to.opacity, t),
        emphasis: lerp(from.emphasis, to.emphasis, t),
        deck: lerp(from.deck, to.deck, t),
    }
}

/// An eased 0-to-1 progress, over the same 240ms ease-out the Bar's content
/// motion follows.
///
/// The collapse uses it to slide the chrome, and the handle uses it to grow
/// under the pointer. The panel window never moves: it always covers the
/// menu-bar band plus the handle's overhang, and the collapse is what the chrome
/// slides against. Moving and resizing a blurred window every frame is what made
/// the old transition stutter.
#[derive(Debug)]
pub struct EasedProgress {
    /// 1 at the far end, 0 at the near one.
    progress: f64,
    from: f64,
    to: f64,
    started: Instant,
    active: bool,
}

impl EasedProgress {
    pub fn new(high: bool, now: Instant) -> Self {
        let progress = if high { 1.0 } else { 0.0 };
        Self {
            progress,
            from: progress,
            to: progress,
            started: now,
            active: false,
        }
    }

    pub fn progress(&self) -> f64 {
        self.progress
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Starts moving toward the end `high` describes: expanded for the collapse,
    /// grown for the handle.
    ///
    /// An interrupted transition restarts from the frame on screen rather than
    /// from the other endpoint, so reversing mid-flight never jumps.
    pub fn set_target(&mut self, high: bool, now: Instant) {
        let target = if high { 1.0 } else { 0.0 };
        if (self.to - target).abs() < f64::EPSILON {
            return;
        }
        self.from = self.progress;
        self.to = target;
        self.started = now;
        self.active = true;
    }

    /// Advances the transition and returns whether the frame on screen has
    /// changed.
    pub fn advance(&mut self, now: Instant) -> bool {
        if !self.active {
            return false;
        }
        let elapsed = now.saturating_duration_since(self.started).as_secs_f64() / DURATION;
        if elapsed >= 1.0 {
            self.progress = self.to;
            self.active = false;
            return true;
        }
        self.progress = lerp(self.from, self.to, ease_out(elapsed));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::BarAlign;
    use super::*;
    use std::collections::HashMap;
    use std::time::Duration;

    fn layout(x: f64) -> BarLayout {
        BarLayout {
            width: 200.0 + x,
            height: 34.0,
            content_width: 200.0 + x,
            content_left: 0.0,
            toolbar_origin: 0.0,
            split: None,
            spans: Vec::new(),
            items: vec![
                PlacedItem {
                    rect: Rect {
                        x: 4.0,
                        y: 4.0,
                        width: 190.0 + x,
                        height: 26.0,
                    },
                    kind: ItemKind::Space {
                        space_id: 1,
                        ordinal: 0,
                        visible: true,
                        focused: true,
                        empty: false,
                        fullscreen: false,
                    },
                },
                PlacedItem {
                    rect: Rect {
                        x: 20.0 + x,
                        y: 6.0,
                        width: 22.0,
                        height: 22.0,
                    },
                    kind: ItemKind::Focus { space_id: 1 },
                },
            ],
        }
    }

    #[test]
    fn toolbar_visibility_and_screen_height_update_clip_regions_immediately() {
        let display = crate::bar::layout::tests::display();
        let now = Instant::now();
        let initial = BarLayout::resolve(&display, 800.0);
        let mut motion = BarMotion::new(&initial, now);
        for (height, mission_control, desktop) in [
            (22.0, false, false),
            (37.0, true, false),
            (24.0, true, true),
        ] {
            let preferences = crate::bar::BarPreferences {
                show_mission_control: mission_control,
                show_desktop: desktop,
                ..Default::default()
            }
            .for_menu_height(height);
            let target = BarLayout::resolve_with_metrics(
                &display,
                800.0,
                &mut HashMap::new(),
                preferences.metrics(),
                BarAlign::Center,
            );
            motion.retarget(&target, now);
            assert!(!motion.is_active());
            assert!((motion.presented.height - height).abs() < f64::EPSILON);
            // The toolbar leads the centred group, so the strip starts where
            // that group's buttons end, not at the panel's left edge.
            assert!(
                (motion.presented.content_left
                    - (motion.presented.toolbar_origin + preferences.toolbar_width()))
                .abs()
                    < f64::EPSILON
            );
            let hits = motion.presented.interaction_layout(&target);
            for item in hits.items.iter().filter(|item| item.rect.width > 0.0) {
                assert!(item.rect.x >= target.content_left);
            }
        }
    }

    #[test]
    fn rapid_retarget_starts_at_presented_frame_without_resetting_on_repeat() {
        let now = Instant::now();
        let mut motion = BarMotion::new(&layout(0.0), now);
        motion.retarget(&layout(80.0), now);
        motion.advance(now + Duration::from_millis(70));
        let middle = motion.presented.clone();
        assert!(middle.width > 200.0 && middle.width < 280.0);
        motion.retarget(&layout(10.0), now + Duration::from_millis(70));
        motion.advance(now + Duration::from_millis(70));
        assert_eq!(middle, motion.presented);
        motion.retarget(&layout(10.0), now + Duration::from_millis(200));
        motion.advance(now + Duration::from_millis(311));
        assert!(!motion.is_active());
        assert_eq!(motion.presented, Presentation::from_layout(&layout(10.0)));
        assert!(!motion.advance(now + Duration::from_secs(1)));
    }

    #[test]
    fn focus_interpolates_and_viewport_never_exceeds_bar() {
        let now = Instant::now();
        let mut motion = BarMotion::new(&layout(0.0), now);
        motion.retarget(&layout(100.0), now);
        motion.advance(now + Duration::from_millis(100));
        let focus = motion
            .presented
            .items
            .iter()
            .find(|item| matches!(item.item.kind, ItemKind::Focus { .. }))
            .unwrap();
        assert!(focus.item.rect.x > 20.0 && focus.item.rect.x < 120.0);
        let clip = motion.presented.viewport(1);
        assert!(clip.contains(focus.item.rect.x, focus.item.rect.y));
        assert!(clip.x >= 0.0 && clip.x + clip.width <= motion.presented.width);
        let mut frame = motion.presented;
        frame.items[0].item.rect.x = -50.0;
        assert!(frame.viewport(1).x.abs() < f64::EPSILON);
    }

    #[test]
    fn space_switch_interpolates_decks_and_clips_every_frame() {
        let now = Instant::now();
        let mut display = crate::bar::layout::tests::display();
        let initial = BarLayout::resolve(&display, 160.0);
        display.spaces[1].visible = false;
        display.spaces[2].visible = true;
        let target = BarLayout::resolve(&display, 160.0);
        let mut motion = BarMotion::new(&initial, now);
        motion.retarget(&target, now);
        for millis in [0, 30, 80, 140, 240] {
            motion.advance(now + Duration::from_millis(millis));
            for item in &motion.presented.items {
                let clip = motion.presented.viewport(item.space_id());
                assert!(clip.x >= 0.0);
                assert!(clip.x + clip.width <= motion.presented.width);
                assert!(clip.y + clip.height <= motion.presented.height);
            }
        }
        assert_eq!(motion.presented, Presentation::from_layout(&target));
    }

    #[test]
    fn hit_testing_uses_presented_positions_and_excludes_departed_windows() {
        let now = Instant::now();
        let mut display = crate::bar::layout::tests::display();
        let initial = BarLayout::resolve(&display, 1200.0);
        display.spaces[1].columns.swap(0, 1);
        display.spaces[1].floating.clear();
        let target = BarLayout::resolve(&display, 1200.0);
        let mut motion = BarMotion::new(&initial, now);
        motion.retarget(&target, now);
        motion.advance(now + Duration::from_millis(70));
        let hits = motion.presented.interaction_layout(&target);
        assert!(
            !hits
                .items
                .iter()
                .any(|item| matches!(item.kind, ItemKind::Window { window_id: 4, .. }))
        );
        for hit in hits
            .items
            .iter()
            .filter(|item| matches!(item.kind, ItemKind::Window { space_id: 11, .. }))
        {
            let visual = motion
                .presented
                .items
                .iter()
                .find(|visual| visual.item.kind == hit.kind)
                .unwrap();
            assert_eq!(hit.rect, visual.item.rect);
            let destination = target
                .items
                .iter()
                .find(|item| item.kind == hit.kind)
                .unwrap();
            assert_ne!(hit.rect, destination.rect);
        }
    }

    #[test]
    fn collapse_and_interrupted_expansion_preserve_single_window_vertical_geometry() {
        let now = Instant::now();
        let mut display = crate::bar::layout::tests::display();
        let mut extra = display.spaces[1].columns[1].clone();
        extra.windows[0].id = 8;
        display.spaces[1].columns.push(extra);
        let initial = BarLayout::resolve(&display, 1200.0);
        let mut motion = BarMotion::new(&initial, now);
        let original = motion.presented.clone();
        display.spaces[1].visible = false;
        let collapsed = BarLayout::resolve(&display, 1200.0);
        motion.retarget(&collapsed, now);
        for millis in [0, 30, 70, 120, 240] {
            motion.advance(now + Duration::from_millis(millis));
            for visual in &motion.presented.items {
                if !matches!(visual.item.kind, ItemKind::Window { space_id: 11, .. }) {
                    continue;
                }
                let before = original
                    .items
                    .iter()
                    .find(|item| item.key() == visual.key())
                    .unwrap();
                if matches!(before.item.kind, ItemKind::Window { stacked: true, .. }) {
                    continue;
                }
                assert!((visual.item.rect.y - before.item.rect.y).abs() < 0.001);
                assert!((visual.item.rect.height - before.item.rect.height).abs() < 0.001);
            }
            if millis == 70 {
                motion.retarget(&initial, now + Duration::from_millis(millis));
            }
        }
    }

    #[test]
    fn stack_collapse_and_interrupted_expansion_converge_to_target_geometry() {
        let now = Instant::now();
        let mut display = crate::bar::layout::tests::display();
        // This test is about the deck: collapsing inactive Spaces is opt-in.
        let expanded = crate::bar::layout::tests::collapsed_layout(&display, 1200.0);
        let mut motion = BarMotion::new(&expanded, now);
        let original = motion.presented.clone();
        display.spaces[1].visible = false;
        let collapsed = crate::bar::layout::tests::collapsed_layout(&display, 1200.0);
        let target = Presentation::from_layout(&collapsed);
        motion.retarget(&collapsed, now);
        for millis in [0, 30, 70, 120, 240] {
            motion.advance(now + Duration::from_millis(millis));
            for visual in &motion.presented.items {
                if !matches!(visual.item.kind, ItemKind::Window { space_id: 11, .. }) {
                    continue;
                }
                let before = original
                    .items
                    .iter()
                    .find(|item| item.key() == visual.key())
                    .unwrap();
                let after = target
                    .items
                    .iter()
                    .find(|item| item.key() == visual.key())
                    .unwrap();
                for (value, from, to) in [
                    (visual.item.rect.y, before.item.rect.y, after.item.rect.y),
                    (
                        visual.item.rect.width,
                        before.item.rect.width,
                        after.item.rect.width,
                    ),
                    (
                        visual.item.rect.height,
                        before.item.rect.height,
                        after.item.rect.height,
                    ),
                ] {
                    assert!(value >= from.min(to) - 0.001 && value <= from.max(to) + 0.001);
                }
            }
        }
        assert_eq!(motion.presented, target);
        for visual in &motion.presented.items {
            if matches!(visual.item.kind, ItemKind::Window { space_id: 11, .. }) {
                assert!((visual.item.rect.y - 6.0).abs() < f64::EPSILON);
                assert!((visual.item.rect.width - 22.0).abs() < f64::EPSILON);
                assert!((visual.item.rect.height - 22.0).abs() < f64::EPSILON);
            }
        }

        motion.retarget(&expanded, now + Duration::from_millis(300));
        motion.advance(now + Duration::from_millis(370));
        let interrupted = motion.presented.clone();
        motion.retarget(&collapsed, now + Duration::from_millis(370));
        motion.advance(now + Duration::from_millis(370));
        for visual in &motion.presented.items {
            let before = interrupted
                .items
                .iter()
                .find(|item| item.key() == visual.key())
                .unwrap();
            assert_eq!(visual.item.rect, before.item.rect);
        }
        motion.advance(now + Duration::from_millis(610));
        assert_eq!(motion.presented, target);
        motion.retarget(&expanded, now + Duration::from_millis(700));
        motion.advance(now + Duration::from_millis(940));
        assert_eq!(motion.presented, original);
    }

    #[test]
    fn collapsed_icons_have_no_backing_or_outline_but_expanded_stacks_keep_theirs() {
        let mut display = crate::bar::layout::tests::display();
        let layout = BarLayout::resolve(&display, 1200.0);
        let frame = Presentation::from_layout(&layout);
        let stack = frame
            .items
            .iter()
            .find(|visual| matches!(visual.item.kind, ItemKind::Window { window_id: 1, .. }))
            .unwrap();
        assert!(stack.icon_decoration_opacity() > 0.0);
        display.spaces[1].visible = false;
        let layout = BarLayout::resolve(&display, 1200.0);
        let frame = Presentation::from_layout(&layout);
        for visual in &frame.items {
            if matches!(
                visual.item.kind,
                ItemKind::Window {
                    collapsed: true,
                    ..
                }
            ) {
                assert!(visual.icon_decoration_opacity().abs() < f64::EPSILON);
            }
        }
    }

    #[test]
    fn collapsing_never_reintroduces_dark_backing_during_motion() {
        let now = Instant::now();
        let mut display = crate::bar::layout::tests::display();
        let expanded = BarLayout::resolve(&display, 1200.0);
        let mut motion = BarMotion::new(&expanded, now);
        display.spaces[1].visible = false;
        motion.retarget(&BarLayout::resolve(&display, 1200.0), now);
        for millis in [0, 30, 100, 240] {
            motion.advance(now + Duration::from_millis(millis));
            for visual in &motion.presented.items {
                if matches!(
                    visual.item.kind,
                    ItemKind::Window {
                        collapsed: true,
                        ..
                    }
                ) {
                    assert!(visual.icon_decoration_opacity().abs() < f64::EPSILON);
                }
            }
        }
    }

    /// A tracked entity built from an index and a generation, the way the ECS
    /// identifies one: the same index at a different generation is a different
    /// window.
    fn entity(index: u32, generation: u32) -> bevy::ecs::entity::Entity {
        bevy::ecs::entity::Entity::from_bits(u64::from(index) | (u64::from(generation) << 32))
    }

    fn tracked(index: u32, generation: u32) -> PresentationKey {
        PresentationKey::Tracked(entity(index, generation))
    }

    /// A Space and the given windows, each with its own identity, native id and
    /// x. Three icons at 10/40/70 is the fixed layout the handover regression
    /// samples.
    fn deck(space_id: u64, windows: &[(PresentationKey, i32, f64)]) -> BarLayout {
        let mut items = vec![PlacedItem {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 110.0,
                height: 34.0,
            },
            kind: ItemKind::Space {
                space_id,
                ordinal: 0,
                visible: true,
                focused: true,
                empty: false,
                fullscreen: false,
            },
        }];
        items.extend(windows.iter().map(|(key, window_id, x)| PlacedItem {
            rect: Rect {
                x: *x,
                y: 6.0,
                width: 22.0,
                height: 22.0,
            },
            kind: ItemKind::Window {
                key: *key,
                window_id: *window_id,
                operable: true,
                space_id,
                column_window_id: None,
                floating: false,
                focused: false,
                bundle_id: "com.example".into(),
                app_name: "Example".into(),
                title: String::new(),
                collapsed: false,
                stacked: false,
                fullscreen: false,
            },
        }));
        BarLayout {
            width: 300.0,
            height: 34.0,
            content_width: 300.0,
            content_left: 0.0,
            toolbar_origin: 0.0,
            split: None,
            spans: Vec::new(),
            items,
        }
    }

    fn three(ids: [i32; 3], xs: [f64; 3]) -> BarLayout {
        deck(
            1,
            &[
                (tracked(1, 0), ids[0], xs[0]),
                (tracked(2, 0), ids[1], xs[1]),
                (tracked(3, 0), ids[2], xs[2]),
            ],
        )
    }

    fn window_ids(frame: &Presentation) -> Vec<i32> {
        frame
            .items
            .iter()
            .filter_map(|visual| match visual.item.kind {
                ItemKind::Window { window_id, .. } => Some(window_id),
                _ => None,
            })
            .collect()
    }

    fn window_by_key(frame: &Presentation, key: PresentationKey) -> Option<&VisualItem> {
        frame.items.iter().find(|visual| {
            matches!(visual.item.kind, ItemKind::Window { key: painted, .. } if painted == key)
        })
    }

    /// The real-machine case: three icons stay at 10/40/70 while a paired Space
    /// handover swaps the middle window's native surface. The window is the same
    /// window, so the icon may not fade, drift or ghost — and the commands it
    /// offers must address the surface it now binds to.
    #[test]
    fn native_only_handover_neither_animates_nor_keeps_the_old_binding() {
        let now = Instant::now();
        let before = three([1, 2, 3], [10.0, 40.0, 70.0]);
        let mut motion = BarMotion::new(&before, now);
        let after = three([1, 22, 3], [10.0, 40.0, 70.0]);
        motion.retarget(&after, now);

        assert!(
            !motion.is_active(),
            "a handover that only replaces the native id must not animate the Bar"
        );
        assert_eq!(
            motion.presented,
            Presentation::from_layout(&after),
            "an ID-only replacement must present the target immediately"
        );
        for millis in [0, 1, 16, 60, 120, 240, 1000] {
            assert!(
                !motion.advance(now + Duration::from_millis(millis)),
                "there is no frame to advance at {millis}ms"
            );
            assert_eq!(
                motion.presented,
                Presentation::from_layout(&after),
                "the presented frame must be unchanged at {millis}ms"
            );
            assert_eq!(
                window_ids(&motion.presented),
                vec![1, 22, 3],
                "exactly the three icons, with the middle one rebound, at {millis}ms"
            );
            for visual in &motion.presented.items {
                if matches!(visual.item.kind, ItemKind::Window { .. }) {
                    assert!(
                        (visual.opacity - 1.0).abs() < f64::EPSILON,
                        "no icon fades at {millis}ms: {}",
                        visual.opacity
                    );
                }
            }
        }

        // The binding the Bar offers is the one it now holds, and it is hit
        // testable where it is drawn.
        let hits = motion.presented.interaction_layout(&after);
        let point = (51.0, 17.0);
        let hit =
            crate::bar::layout::window_at(&hits, point).expect("the middle icon is addressable");
        assert!(
            matches!(hit.kind, ItemKind::Window { window_id: 22, .. }),
            "a click on the icon must command the current native surface, got {:?}",
            hit.kind
        );
    }

    /// The same, but the replacement's native id happens to be the id a third
    /// icon once used. Identity is the entity, so nothing is inherited by
    /// coincidence.
    #[test]
    fn a_native_id_that_moved_between_icons_does_not_transfer_identity() {
        let now = Instant::now();
        let before = three([1, 2, 3], [10.0, 40.0, 70.0]);
        let mut motion = BarMotion::new(&before, now);
        // The third window is gone and the middle one now binds to its id.
        let after = deck(1, &[(tracked(1, 0), 1, 10.0), (tracked(2, 0), 3, 40.0)]);
        motion.retarget(&after, now);
        assert!(
            motion.is_active(),
            "a window leaving is a real change and still animates"
        );
        motion.advance(now + Duration::from_millis(120));
        let faded = motion
            .presented
            .items
            .iter()
            .find(|visual| {
                matches!(
                    visual.item.kind,
                    ItemKind::Window {
                        key: PresentationKey::Tracked(entity),
                        ..
                    } if entity == self::entity(3, 0)
                )
            })
            .expect("the departed window fades out");
        assert!(
            faded.opacity < 1.0,
            "the departed window fades out rather than being adopted by the id it left"
        );
    }

    /// A genuine insertion is still a movement: the icon drifts in from the end
    /// of the lane and fades up, which is what tells apart "a window arrived"
    /// from "a window was rebound".
    #[test]
    fn an_inserted_window_still_enters_and_a_removed_one_still_leaves() {
        let now = Instant::now();
        let before = three([1, 2, 3], [10.0, 40.0, 70.0]);
        let mut motion = BarMotion::new(&before, now);
        let mut inserted = before.clone();
        inserted.items.push(PlacedItem {
            rect: Rect {
                x: 100.0,
                y: 6.0,
                width: 22.0,
                height: 22.0,
            },
            kind: ItemKind::Window {
                key: tracked(4, 0),
                window_id: 4,
                operable: true,
                space_id: 1,
                column_window_id: None,
                floating: false,
                focused: false,
                bundle_id: "com.example".into(),
                app_name: "Example".into(),
                title: String::new(),
                collapsed: false,
                stacked: false,
                fullscreen: false,
            },
        });
        motion.retarget(&inserted, now);
        assert!(motion.is_active(), "an insertion animates");
        motion.advance(now + Duration::from_millis(1));
        let mut ids = window_ids(&motion.presented);
        ids.sort_unstable();
        assert_eq!(
            ids,
            vec![1, 2, 3, 4],
            "a real insertion adds one icon, not two"
        );
        let entered = window_by_key(&motion.presented, tracked(4, 0)).expect("the new icon paints");
        assert!(
            entered.opacity < 1.0,
            "the new icon fades up: {}",
            entered.opacity
        );
        assert!(
            entered.item.rect.x > 70.0 && entered.item.rect.x < 100.0,
            "the new icon drifts in from the end of the lane, got {}",
            entered.item.rect.x
        );
        motion.advance(now + Duration::from_millis(240));
        assert_eq!(
            motion.presented,
            Presentation::from_layout(&inserted),
            "the insertion settles on its own layout"
        );

        // And the removal is the mirror image.
        motion.retarget(&before, now + Duration::from_millis(300));
        assert!(motion.is_active(), "a removal animates");
        motion.advance(now + Duration::from_millis(301));
        let mut ids = window_ids(&motion.presented);
        ids.sort_unstable();
        assert_eq!(
            ids,
            vec![1, 2, 3, 4],
            "the departing icon is still painted while it fades"
        );
        let departed = window_by_key(&motion.presented, tracked(4, 0)).expect("it still paints");
        assert!(
            departed.opacity < 1.0,
            "the departing icon fades out: {}",
            departed.opacity
        );
        assert!(
            departed.item.rect.x < 100.0 && departed.item.rect.x > 70.0,
            "the departing icon drifts toward the lane's end, got {}",
            departed.item.rect.x
        );
        motion.advance(now + Duration::from_millis(600));
        assert_eq!(motion.presented, Presentation::from_layout(&before));
    }

    /// A reused entity index at a new generation is a different window. The Bar
    /// must not hand the new window the dead one's icon just because the two
    /// share an index.
    #[test]
    fn a_reused_entity_index_does_not_inherit_the_previous_icon() {
        let now = Instant::now();
        let before = three([1, 2, 3], [10.0, 40.0, 70.0]);
        let mut motion = BarMotion::new(&before, now);
        let after = deck(
            1,
            &[
                (tracked(1, 0), 1, 10.0),
                (tracked(2, 1), 2, 40.0),
                (tracked(3, 0), 3, 70.0),
            ],
        );
        motion.retarget(&after, now);
        assert!(
            motion.is_active(),
            "a different window at the same index is a real change"
        );
        motion.advance(now + Duration::from_millis(1));
        let same_id: Vec<&VisualItem> = motion
            .presented
            .items
            .iter()
            .filter(|visual| matches!(visual.item.kind, ItemKind::Window { window_id: 2, .. }))
            .collect();
        assert_eq!(
            same_id.len(),
            2,
            "the old window leaves and the new one enters; neither inherits the other"
        );
        for visual in same_id {
            assert!(
                visual.opacity < 1.0,
                "both the outgoing and the incoming icon transition: {}",
                visual.opacity
            );
        }
        assert_eq!(
            motion
                .presented
                .items
                .iter()
                .filter(|visual| {
                    matches!(
                        visual.item.kind,
                        ItemKind::Window {
                            key: PresentationKey::Tracked(entity),
                            ..
                        } if entity == self::entity(2, 1)
                    )
                })
                .count(),
            1,
            "the new generation is the window that stays"
        );
        motion.advance(now + Duration::from_millis(240));
        assert_eq!(motion.presented, Presentation::from_layout(&after));
    }
}
