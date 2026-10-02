//! Diff: what changed between the presented layout and a target layout.
//!
//! [`diff_desktop_layout`] is pure and compares two complete values, so a
//! caller can assert a whole difference list without a `World`. It runs when the
//! target changes, not every frame, and it owns the snap decision: a change is
//! marked `snap` when the Space is mid-swipe or the move is a vertical parking
//! jump, and the animation stage then skips it.

use bevy::math::IRect;

use super::render::DesktopLayout;

/// One window's move from the layout it currently presents to the new target.
///
/// `snap` means "go straight to `to`, no animation".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FrameChange {
    pub entity: bevy::ecs::entity::Entity,
    pub from: IRect,
    pub to: IRect,
    pub snap: bool,
}

/// Computes the changes that take `current` to `target`.
///
/// An entity present in `target` but absent from `current` has no presented
/// frame to animate from and is reported against its own target, i.e. no
/// change; `current` is expected to cover every member the caller wants moved.
pub(crate) fn diff_desktop_layout(
    current: &DesktopLayout,
    target: &DesktopLayout,
) -> Vec<FrameChange> {
    let mut changes = Vec::new();
    for (entity, to) in target.entries() {
        let Some(from) = current.get(entity) else {
            continue;
        };
        if from == to {
            continue;
        }
        let snap = target.swiping()
            || (i64::from(from.min.y) - i64::from(to.min.y)).abs()
                > i64::from(target.vertical_move_threshold());
        changes.push(FrameChange {
            entity,
            from,
            to,
            snap,
        });
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::World;

    fn layout(
        version: u64,
        swiping: bool,
        threshold: i32,
        frames: &[(bevy::ecs::entity::Entity, IRect)],
    ) -> DesktopLayout {
        let mut layout = DesktopLayout::new()
            .with_version(version)
            .with_snap_policy(swiping, threshold);
        for (entity, frame) in frames {
            layout.insert(*entity, *frame);
        }
        layout
    }

    #[test]
    fn identical_layouts_have_no_changes() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let frame = IRect::new(0, 0, 100, 100);
        let current = layout(0, false, 600, &[(entity, frame)]);
        let target = layout(1, false, 600, &[(entity, frame)]);
        assert!(diff_desktop_layout(&current, &target).is_empty());
    }

    #[test]
    fn a_moved_window_reports_its_exact_from_and_to() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let from = IRect::new(0, 0, 100, 100);
        let to = IRect::new(40, 0, 140, 100);
        let current = layout(0, false, 600, &[(entity, from)]);
        let target = layout(1, false, 600, &[(entity, to)]);
        assert_eq!(
            diff_desktop_layout(&current, &target),
            vec![FrameChange {
                entity,
                from,
                to,
                snap: false
            }]
        );
    }

    #[test]
    fn a_swipe_snaps_every_change() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let current = layout(0, false, 600, &[(entity, IRect::new(0, 0, 100, 100))]);
        let target = layout(1, true, 600, &[(entity, IRect::new(10, 0, 110, 100))]);
        let changes = diff_desktop_layout(&current, &target);
        assert_eq!(changes.len(), 1);
        assert!(changes[0].snap);
    }

    #[test]
    fn a_deep_vertical_move_snaps_but_a_short_one_animates() {
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let near = IRect::new(0, 100, 100, 200);
        let far = IRect::new(0, 100 + 700, 100, 200 + 700);
        let short = IRect::new(0, 400, 100, 500);
        let current = layout(0, false, 600, &[(entity, near)]);
        let short_target = layout(1, false, 600, &[(entity, short)]);
        assert!(!diff_desktop_layout(&current, &short_target)[0].snap);
        let far_target = layout(1, false, 600, &[(entity, far)]);
        assert!(diff_desktop_layout(&current, &far_target)[0].snap);
    }

    #[test]
    fn an_entity_the_current_layout_lacks_is_not_changed() {
        let mut world = World::new();
        let present = world.spawn_empty().id();
        let missing = world.spawn_empty().id();
        let current = layout(0, false, 600, &[(present, IRect::new(0, 0, 10, 10))]);
        let target = layout(
            1,
            false,
            600,
            &[
                (present, IRect::new(5, 0, 15, 10)),
                (missing, IRect::new(0, 0, 10, 10)),
            ],
        );
        let changes = diff_desktop_layout(&current, &target);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].entity, present);
    }
}
