//! Settled attention transitions: where the user's attention is, per display,
//! as one coherent event.
//!
//! Raw focus observations flap — a menu click moves focus away and back within
//! milliseconds — so nothing here debounces. The emitter publishes every
//! confirmed transition with its old and new state, exactly as observed, and
//! each subscriber filters for itself: the Bar holds newcomers in a
//! [`SettleGate`] past menu-click flicker, while a logger may record the raw
//! stream untouched.

use std::collections::HashMap;
use std::time::Instant;

use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::Has;
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Query, Res, ResMut};

use crate::ecs::ActiveWorkspaceMarker;
use crate::ecs::focus::FocusCoordinator;
use crate::ecs::layout::LayoutStrip;
use crate::manager::Display;

/// Where attention sits on one display: the focused Space and the focused
/// window. The window is the stable entity, never the native id a handover
/// rebinds, so a surface swap without a user-visible switch emits nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attention {
    pub space: Option<u64>,
    pub window: Option<Entity>,
}

/// One confirmed attention change on one display, old state and new state
/// together. Emitted raw — flicker included — so subscribers see the same
/// truth and apply their own policy.
#[derive(Clone, Debug, PartialEq)]
pub struct AttentionTransition {
    pub display: u32,
    pub old: Attention,
    pub new: Attention,
}

/// The emitter's outbox. A dedicated resource rather than a two-frame message:
/// consumers on gated schedules (the Bar's snapshot update runs only when
/// dirty) must not lose a transition to expiry.
#[derive(Debug, Default, Resource)]
pub struct AttentionInbox {
    queue: Vec<AttentionTransition>,
}

impl AttentionInbox {
    pub fn push(&mut self, transition: AttentionTransition) {
        self.queue.push(transition);
    }

    pub fn drain(&mut self) -> Vec<AttentionTransition> {
        std::mem::take(&mut self.queue)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.queue.len()
    }
}

/// The emitter's memory: the last published attention per display, so only
/// changes publish. Pruned to the displays present, like the Bar's own table.
#[derive(Debug, Default, Resource)]
pub(crate) struct AttentionTracker {
    last: HashMap<u32, Attention>,
}

/// A generic settle gate: hold newcomers past flicker, one policy per owner.
///
/// Feed every state you see; `poll` hands it back once when it has held still
/// past the delay. A round trip to the baseline clears silently, the first
/// sighting never fires (startup is not a transition), and `cancel` stands
/// down without firing.
#[derive(Debug)]
pub struct SettleGate<S> {
    settle: std::time::Duration,
    last: Option<S>,
    anchor: Option<S>,
    since: Option<Instant>,
}

impl<S> SettleGate<S> {
    pub fn new(settle: std::time::Duration) -> Self {
        Self {
            settle,
            last: None,
            anchor: None,
            since: None,
        }
    }

    pub fn cancel(&mut self) {
        self.anchor = None;
        self.since = None;
    }
}

impl<S: Clone + PartialEq> SettleGate<S> {
    /// Feeds the latest state. A change past the first sighting starts (but
    /// never restarts) the settle clock from the pre-flap baseline.
    pub fn push(&mut self, current: S, now: Instant) {
        if self.last.as_ref() == Some(&current) {
            return;
        }
        if self.since.is_none() {
            self.anchor = self.last.clone();
            self.since = Some(now);
        }
        self.last = Some(current);
    }

    /// Returns the settled state once: past the delay and net-different from
    /// the baseline. Anything else — still settling or round-tripped — returns
    /// `None`. The very first push always counts: the emitter seeds its
    /// baseline silently, so the first event it publishes is a real change.
    pub fn poll(&mut self, now: Instant) -> Option<S> {
        let since = self.since.as_ref()?;
        if now.saturating_duration_since(*since) < self.settle {
            return None;
        }
        self.since = None;
        let anchor = self.anchor.take();
        match (anchor, self.last.clone()) {
            (Some(baseline), Some(current)) if baseline == current => None,
            (_, Some(current)) => Some(current),
            _ => None,
        }
    }
}

/// Reads this frame's attention for every display and publishes whatever
/// changed since the last emission.
pub(crate) fn emit_attention_transitions(
    workspaces: Query<(&ChildOf, &LayoutStrip, Has<ActiveWorkspaceMarker>)>,
    displays: Query<(&Display, Entity)>,
    focus: Option<Res<FocusCoordinator>>,
    mut tracker: ResMut<AttentionTracker>,
    mut inbox: ResMut<AttentionInbox>,
) {
    let snapshot = focus.as_deref().map(FocusCoordinator::snapshot);
    // Display entity -> display id, the join the state document uses.
    let ids: HashMap<Entity, u32> = displays
        .iter()
        .map(|(display, entity)| (entity, display.id()))
        .collect();
    let mut seen = Vec::new();
    for (display, _) in &displays {
        let display_id = display.id();
        seen.push(display_id);
        let space = workspaces
            .iter()
            .filter(|(child, _, active)| *active && ids.get(&child.parent()) == Some(&display_id))
            .map(|(_, strip, _)| strip.id())
            .next();
        let window = match (space, snapshot) {
            (Some(space_id), Some(focus)) => focus
                .requested_in_space(space_id)
                .or_else(|| focus.confirmed_entity()),
            _ => None,
        };
        let current = Attention { space, window };
        // First sighting seeds the baseline; startup is not a switch.
        if let Some(old) = tracker.last.insert(display_id, current)
            && old != current
        {
            inbox.push(AttentionTransition {
                display: display_id,
                old,
                new: current,
            });
        }
    }
    tracker.last.retain(|id, _| seen.contains(id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::ecs::world::World;
    use bevy::math::IRect;

    use crate::ecs::focus::{FocusCoordinator, FocusSignal};
    use crate::manager::Display;

    /// One display with two workspaces, the first active, and no focus: the
    /// emitter's baseline seeds silently from here.
    fn world() -> World {
        let mut world = World::new();
        world.init_resource::<AttentionTracker>();
        world.init_resource::<AttentionInbox>();
        world.insert_resource(FocusCoordinator::default());
        let display = world
            .spawn((Display::new(1, IRect::new(0, 0, 1200, 800), 24),))
            .id();
        world.spawn((
            ChildOf(display),
            LayoutStrip::new(10),
            ActiveWorkspaceMarker,
        ));
        world.spawn((ChildOf(display), LayoutStrip::new(11)));
        world
            .run_system_once(emit_attention_transitions)
            .expect("the baseline seeds");
        assert_eq!(
            world.resource::<AttentionInbox>().len(),
            0,
            "startup emits nothing"
        );
        world
    }

    fn inbox(world: &mut World) -> Vec<AttentionTransition> {
        world.resource_mut::<AttentionInbox>().drain()
    }

    #[test]
    fn a_space_switch_publishes_old_and_new() {
        let mut world = world();
        let (active, idle): (Entity, Entity) = {
            let mut strips = world.query::<(Entity, &LayoutStrip)>();
            let mut ids: Vec<(Entity, u64)> = strips
                .iter(&world)
                .map(|(entity, strip)| (entity, strip.id()))
                .collect();
            ids.sort_by_key(|(_, id)| *id);
            (ids[0].0, ids[1].0)
        };
        world.entity_mut(active).remove::<ActiveWorkspaceMarker>();
        world.entity_mut(idle).insert(ActiveWorkspaceMarker);
        world
            .run_system_once(emit_attention_transitions)
            .expect("a switch publishes");
        assert_eq!(
            inbox(&mut world),
            vec![AttentionTransition {
                display: 1,
                old: Attention {
                    space: Some(10),
                    window: None,
                },
                new: Attention {
                    space: Some(11),
                    window: None,
                },
            }]
        );
        // Settled: a second scan stays silent.
        world
            .run_system_once(emit_attention_transitions)
            .expect("steady state is silent");
        assert!(inbox(&mut world).is_empty());
    }

    #[test]
    fn a_confirmed_window_change_publishes() {
        let mut world = world();
        let first = world.spawn(()).id();
        let second = world.spawn(()).id();
        let generation = world
            .resource_mut::<FocusCoordinator>()
            .observe(FocusSignal::Resolve {
                pid: None,
                candidate: None,
            })
            .generation()
            .expect("a resolve opens a generation");
        world
            .resource_mut::<FocusCoordinator>()
            .observe(FocusSignal::Tracked {
                generation,
                entity: first,
                window_id: 1,
            });
        world
            .run_system_once(emit_attention_transitions)
            .expect("a focus change publishes");
        let transitions = inbox(&mut world);
        assert_eq!(transitions.len(), 1);
        assert_eq!(transitions[0].display, 1);
        assert_eq!(transitions[0].old.window, None);
        assert_eq!(transitions[0].new.window, Some(first));
        assert_eq!(transitions[0].new.space, Some(10));

        let generation = world
            .resource_mut::<FocusCoordinator>()
            .observe(FocusSignal::Resolve {
                pid: None,
                candidate: None,
            })
            .generation()
            .expect("a resolve opens a generation");
        world
            .resource_mut::<FocusCoordinator>()
            .observe(FocusSignal::Tracked {
                generation,
                entity: second,
                window_id: 2,
            });
        world
            .run_system_once(emit_attention_transitions)
            .expect("a second change publishes");
        let transitions = inbox(&mut world);
        assert_eq!(transitions.len(), 1);
        assert_eq!(transitions[0].old.window, Some(first));
        assert_eq!(transitions[0].new.window, Some(second));
    }

    #[test]
    fn the_gate_fires_once_past_the_delay() {
        use std::time::Duration;
        let mut gate = SettleGate::new(Duration::from_millis(350));
        let start = Instant::now();
        // The emitter seeds its baseline silently, so the first push the gate
        // ever sees is a real change and fires past the delay.
        gate.push("b", start);
        assert!(gate.poll(start + Duration::from_millis(349)).is_none());
        assert_eq!(gate.poll(start + Duration::from_millis(350)), Some("b"));
        assert!(gate.poll(start + Duration::from_millis(900)).is_none());
        // Settled: feeding the same state stays silent.
        gate.push("b", start + Duration::from_secs(1));
        assert!(gate.poll(start + Duration::from_secs(2)).is_none());
    }

    #[test]
    fn a_round_trip_clears_without_firing() {
        use std::time::Duration;
        let mut gate = SettleGate::new(Duration::from_millis(350));
        let start = Instant::now();
        gate.push("a", start);
        assert_eq!(gate.poll(start + Duration::from_millis(400)), Some("a"));
        gate.push("b", start + Duration::from_millis(500));
        gate.push("a", start + Duration::from_millis(600));
        assert!(gate.poll(start + Duration::from_secs(1)).is_none());
        // Settled back on the baseline: a later real change still fires.
        gate.push("c", start + Duration::from_millis(1100));
        assert_eq!(gate.poll(start + Duration::from_millis(1450)), Some("c"));
    }

    #[test]
    fn churn_past_the_deadline_fires_on_net_change() {
        use std::time::Duration;
        let mut gate = SettleGate::new(Duration::from_millis(350));
        let start = Instant::now();
        gate.push("a", start);
        assert_eq!(gate.poll(start + Duration::from_millis(400)), Some("a"));
        gate.push("b", start + Duration::from_millis(500));
        gate.push("c", start + Duration::from_millis(600));
        assert_eq!(gate.poll(start + Duration::from_millis(900)), Some("c"));
    }

    #[test]
    fn cancel_stands_down() {
        use std::time::Duration;
        let mut gate = SettleGate::new(Duration::from_millis(350));
        let start = Instant::now();
        gate.push("a", start);
        gate.push("b", start);
        gate.cancel();
        assert!(gate.poll(start + Duration::from_millis(900)).is_none());
    }
}
