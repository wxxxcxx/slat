//! `LayoutStrip` structural membership has one command surface.
//!
//! Every production edit that adds a window to a strip or removes it states a
//! [`MembershipEdit`] and applies it through [`membership::apply`], or uses one of
//! the named whole-strip commands in [`membership::batch`]
//! ([ADR 0043](../../docs/adr/0043-membership-has-one-command-surface.md)). The
//! tests below pin the two things that surface must not lose — the column
//! identity, order and item weights a move carries — and the one thing it must
//! make checkable: that no production file writes a strip directly any more.

use bevy::prelude::*;

use crate::ecs::layout::{EntryPlacement, LayoutStrip, WindowItem};
use crate::ecs::membership::{self, Departure, batch};

/// A strip holding one single-window column per entity, in `entities` order.
fn strip_of(entities: &[Entity]) -> LayoutStrip {
    let mut strip = LayoutStrip::default();
    for entity in entities {
        strip.append(*entity);
    }
    strip
}

#[test]
fn enter_lands_a_fresh_column_after_the_whole_anchored_column() {
    let mut world = World::new();
    let (a, b, c, arrival) = (
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
    );
    let mut strip = strip_of(&[a, b, c]);
    strip.stack(c).expect("c stacks onto b");
    let anchored = strip.column_id(b).expect("the anchored column");

    let change = membership::apply(
        &mut strip,
        membership::enter(arrival, EntryPlacement::AfterColumn(b)),
    );

    assert!(change.changed, "the arrival changed the structure");
    assert_eq!(
        strip.all_windows(),
        vec![a, b, c, arrival],
        "the new column lands after every member of the anchored column"
    );
    let inserted = change.column.expect("the arrival reports its column");
    assert_ne!(
        inserted, anchored,
        "an anchor never makes the arrival a member of its column (ADR 0033)"
    );
    assert_eq!(
        strip
            .column_containing(b)
            .expect("anchored column")
            .items()
            .len(),
        2,
        "the anchored column keeps its stack"
    );
}

#[test]
fn enter_without_a_resolving_anchor_appends() {
    let mut world = World::new();
    let (a, arrival, gone) = (
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
    );
    let mut strip = strip_of(&[a]);

    let change = membership::apply(
        &mut strip,
        membership::enter(arrival, EntryPlacement::AfterColumn(gone)),
    );

    assert!(change.changed);
    assert_eq!(strip.all_windows(), vec![a, arrival]);
}

#[test]
fn restore_returns_the_window_to_the_slot_it_left() {
    let mut world = World::new();
    let (a, b, c) = (
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
    );
    let mut strip = strip_of(&[a, b, c]);
    let left = membership::apply(&mut strip, membership::leave(b, Departure::Hidden));
    assert_eq!(
        left.previous_index,
        Some(1),
        "a leaving edit reports the slot to remember"
    );
    assert_eq!(strip.all_windows(), vec![a, c]);

    let restored = membership::apply(
        &mut strip,
        membership::restore(b, left.previous_index.unwrap()),
    );

    assert!(restored.changed);
    assert_eq!(
        strip.all_windows(),
        vec![a, b, c],
        "the remembered slot decides, not the focus coordinator"
    );
    let restored_column = restored.column.expect("the restore reports its column");
    assert_eq!(
        strip.column_containing(b).expect("b is back").state().id,
        restored_column
    );
}

#[test]
fn leaving_keeps_the_survivors_column_identity_and_advances_the_revision() {
    let mut world = World::new();
    let (a, b) = (world.spawn_empty().id(), world.spawn_empty().id());
    let mut strip = strip_of(&[a, b]);
    let survivor = strip.column_id(a).expect("a column");
    let revision = strip.structure_revision();

    let change = membership::apply(&mut strip, membership::leave(b, Departure::Retire));

    assert!(change.changed);
    assert_eq!(strip.all_windows(), vec![a]);
    assert_eq!(
        strip.column_id(a),
        Some(survivor),
        "identity is not reallocated"
    );
    assert_eq!(strip.structure_revision(), revision + 1);
}

#[test]
fn enter_restore_and_leave_are_idempotent() {
    let mut world = World::new();
    let (a, b) = (world.spawn_empty().id(), world.spawn_empty().id());
    let mut strip = strip_of(&[a]);

    let first = membership::apply(&mut strip, membership::enter(b, EntryPlacement::LastColumn));
    assert!(first.changed);
    let after_enter = strip.structure_revision();
    let again = membership::apply(&mut strip, membership::enter(b, EntryPlacement::LastColumn));
    assert!(!again.changed, "a second enter changes nothing");
    assert_eq!(again.column, first.column, "and reports the same column");
    assert_eq!(strip.structure_revision(), after_enter);

    let restore = membership::apply(&mut strip, membership::restore(b, 0));
    assert!(!restore.changed, "restoring a member changes nothing");
    assert_eq!(strip.structure_revision(), after_enter);
    assert_eq!(strip.all_windows(), vec![a, b], "and never duplicates it");

    let leave = membership::apply(&mut strip, membership::leave(b, Departure::Placement));
    assert!(leave.changed);
    let after_leave = strip.structure_revision();
    let leave_again = membership::apply(&mut strip, membership::leave(b, Departure::Placement));
    assert!(!leave_again.changed, "a second leave changes nothing");
    assert_eq!(strip.structure_revision(), after_leave);
}

#[test]
fn leaving_one_native_tab_keeps_the_other_member_and_the_item() {
    let mut world = World::new();
    let (leader, follower) = (world.spawn_empty().id(), world.spawn_empty().id());
    let mut strip = strip_of(&[leader]);
    strip
        .convert_to_tab_group(leader, follower)
        .expect("the two windows become one item");
    let item = strip
        .column_containing(leader)
        .and_then(|column| column.items().first().map(WindowItem::id))
        .expect("one item backs the group");

    membership::apply(&mut strip, membership::leave(follower, Departure::Hidden));

    assert_eq!(strip.all_windows(), vec![leader]);
    let surviving = strip
        .column_containing(leader)
        .expect("the leader is still a member");
    assert_eq!(
        surviving.items().len(),
        1,
        "the item survives with one member"
    );
    assert_eq!(
        surviving.items()[0].id(),
        item,
        "the surviving half keeps the item it already backed"
    );
}

#[test]
fn handover_carries_column_order_identity_and_weights() {
    let mut world = World::new();
    let (a, b, existing) = (
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
    );
    let mut carried = strip_of(&[a, b]);
    carried.stack(b).expect("b stacks onto a");
    carried
        .set_height_weight(a, 0.25)
        .expect("a carries an authored weight");
    let carried_ids = carried
        .column_states()
        .map(|state| state.id)
        .collect::<Vec<_>>();

    // The target already holds one of the carried windows, which is what a
    // retried handover looks like.
    let mut target = strip_of(&[existing, b]);
    let existing_id = target.column_id(existing).expect("the incumbent column");

    batch::handover(&mut target, &mut carried);

    assert_eq!(
        target.all_windows(),
        vec![existing, a, b],
        "the carried columns land in order and b is not duplicated"
    );
    assert_eq!(
        target.column_id(existing),
        Some(existing_id),
        "the incumbent column keeps its identity"
    );
    let landed = target
        .column_containing(a)
        .expect("the carried column is in the target");
    assert_eq!(
        landed.state().id,
        carried_ids[0],
        "the carried column keeps its identity (ADR 0028)"
    );
    assert_eq!(landed.items().len(), 2, "the stack travels with the column");
    assert!(
        (landed.items()[0].weight() - 0.25).abs() < f64::EPSILON,
        "the authored weight travels with the item"
    );
    assert!(carried.all_windows().is_empty(), "the carry is a move");
}

#[test]
fn extract_splits_a_native_tab_group_without_reusing_identity() {
    let mut world = World::new();
    let (leader, follower) = (world.spawn_empty().id(), world.spawn_empty().id());
    let mut source = strip_of(&[leader]);
    source
        .convert_to_tab_group(leader, follower)
        .expect("the two windows become one item");
    source
        .set_height_weight(leader, 0.4)
        .expect("the item carries an authored weight");
    let original = source
        .column_containing(leader)
        .expect("the tabs column")
        .state()
        .id;

    let selected = std::collections::HashSet::from([follower]);
    let carried = batch::extract(&mut source, &selected);

    assert_eq!(source.all_windows(), vec![leader]);
    assert_eq!(carried.all_windows(), vec![follower]);
    let remainder = source
        .column_containing(leader)
        .expect("the leader stays")
        .state()
        .id;
    let split = carried
        .column_containing(follower)
        .expect("the follower left")
        .state()
        .id;
    assert_ne!(remainder, original, "the remainder is its own column now");
    assert_ne!(split, original, "the carried half is its own column now");
    assert_ne!(remainder, split, "no identity is used twice");
}

#[test]
fn rebuild_keeps_the_order_of_the_windows_that_stay() {
    let mut world = World::new();
    let (a, b, c, d) = (
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
    );
    let mut strip = strip_of(&[a, b, c]);
    let b_id = strip.column_id(b).expect("b column");

    let report = batch::rebuild(&mut strip, &[c, b, d]);

    assert_eq!(
        strip.all_windows(),
        vec![b, c, d],
        "survivors keep their relative order and the native order adds the rest"
    );
    assert_eq!(report.removed, 1, "a left");
    assert_eq!(report.appended, 1, "d arrived");
    assert_eq!(
        strip.column_id(b),
        Some(b_id),
        "a rebuild does not reallocate a surviving column"
    );
}

#[test]
fn admit_group_lands_one_item_and_regroups_at_the_lowest_index() {
    let mut world = World::new();
    let (a, b, c) = (
        world.spawn_empty().id(),
        world.spawn_empty().id(),
        world.spawn_empty().id(),
    );
    let mut strip = strip_of(&[a, c]);

    batch::admit_group(&mut strip, &[a, b]);

    assert_eq!(strip.all_windows(), vec![a, b, c]);
    assert_eq!(
        strip
            .column_containing(a)
            .expect("one column backs the group")
            .items()
            .len(),
        1,
        "the group is one logical item, not two columns"
    );
    assert_eq!(strip.len(), 2, "the strip lost no other column");
}

/// Every reason a departure can state is actually stated somewhere in production
/// code, and every edit variant is actually used. A variant nothing constructs is
/// a claim the audit trail does not make.
#[test]
fn every_membership_reason_is_used_in_production() {
    let tree = production_sources();
    for reason in [
        "Placement",
        "Hidden",
        "Fullscreen",
        "SpaceChange",
        "Retire",
        "Retile",
        "Handover",
    ] {
        assert!(
            tree.contains(&format!("Departure::{reason}")),
            "Departure::{reason} is declared but no production caller states it"
        );
    }
    for variant in ["Enter", "Restore", "Leave"] {
        assert!(
            tree.contains(&format!("MembershipEdit::{variant}"))
                || tree.contains(&format!("membership::{variant}(")),
            "MembershipEdit::{variant} has no production caller"
        );
    }
    assert!(
        tree.contains("membership::leave_everywhere("),
        "the placement writer drops membership through the one surface"
    );
}

/// The read-only dimensions beside membership must not have grown a structural
/// writer: parking keeps a column by definition (ADR 0025), and the visibility
/// module is the platform's owner, not the strip's.
#[test]
fn parking_and_visibility_do_not_write_membership() {
    for module in ["tiled_visibility.rs", "participation.rs"] {
        let text = production_only(&format!("{}/src/ecs/{module}", env!("CARGO_MANIFEST_DIR")));
        assert!(
            !text.contains("membership::"),
            "{module} must not edit structural membership"
        );
    }
}

/// The claim of audit A14 is a count, so it is checked as one: outside the two
/// files that implement membership (`layout.rs` holds the primitives,
/// `membership.rs` the commands), no production file calls a `LayoutStrip`
/// structural mutator on a strip binding.
///
/// Column *ordering* is deliberately not in that set. `move_column_relative` and
/// `swap_items` reorder members that are already in the strip; they add and remove
/// nothing, so they are not membership edits and stay with the command that owns
/// the order (documented in `docs/ARCHITECTURE.md`, "One command surface for
/// structural membership").
#[test]
fn no_production_file_edits_a_strip_directly() {
    const ALLOWED: [&str; 2] = ["ecs/layout.rs", "ecs/membership.rs"];
    let receivers = [
        "strip",
        "active_strip",
        "target_strip",
        "source_strip",
        "captured",
        "projection",
        "target",
        "source",
    ];
    let mutators = [
        "append",
        "insert_at",
        "insert_after",
        "append_tab_group",
        "insert_tab_group_at",
        "append_column",
        "append_strip",
        "take_windows_preserving_layout",
        "remove",
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root.clone()];
    let mut scanned = 0usize;
    let mut offenders = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("the source tree is readable") {
            let path = entry.expect("a readable directory entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name == "tests") {
                    continue;
                }
                pending.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name == "tests.rs" || name == "membership.rs" {
                continue;
            }
            let relative = path
                .strip_prefix(&root)
                .expect("the file is under src")
                .to_string_lossy()
                .replace('\\', "/");
            if ALLOWED.contains(&relative.as_str()) {
                continue;
            }
            let text = production_only(&path.to_string_lossy());
            scanned += 1;
            for (number, line) in text.lines().enumerate() {
                let compact = line.split_whitespace().collect::<Vec<_>>().join(" ");
                let edits = mutators.iter().any(|mutator| {
                    receivers
                        .iter()
                        .any(|receiver| compact.contains(&format!("{receiver}.{mutator}(")))
                });
                if edits {
                    offenders.push(format!("{relative}:{} {}", number + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        scanned > 40,
        "the scan must reach the tree, saw {scanned} files"
    );
    assert!(
        offenders.is_empty(),
        "structural membership is edited outside its one command surface: {offenders:#?}"
    );
}

/// The file's text with every inline `#[cfg(test)] mod .. { .. }` body removed.
///
/// A test module's body is always indented inside the module, so the first line
/// that is exactly `}` at the module's own indentation closes it. That boundary
/// costs no lexer, and it is what keeps a fixture's `strip.append(..)` out of the
/// production scan without hiding the production code that follows the module
/// (`layout.rs` declares `enter_layout` after its test module).
fn production_only(path: &str) -> String {
    let text = std::fs::read_to_string(path).expect("a readable source file");
    let lines = text.lines().collect::<Vec<_>>();
    let mut kept = Vec::with_capacity(lines.len());
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        let mut declaration = index + 1;
        while declaration < lines.len() {
            let attribute = lines[declaration].trim();
            if attribute.is_empty() {
                declaration += 1;
                continue;
            }
            if attribute.starts_with("#[") && attribute.ends_with(']') {
                declaration += 1;
                continue;
            }
            if attribute.starts_with("#[") {
                // A multi-line attribute: it ends where its brackets balance.
                let mut opened = 0usize;
                let mut closed = 0usize;
                while declaration < lines.len() {
                    let line = lines[declaration];
                    opened += line.matches('[').count();
                    closed += line.matches(']').count();
                    declaration += 1;
                    if closed >= opened {
                        break;
                    }
                }
                continue;
            }
            break;
        }
        let opens_test_module = line.trim() == "#[cfg(test)]"
            && lines.get(declaration).is_some_and(|declaration| {
                let declaration = declaration.trim_start();
                declaration.split_whitespace().any(|word| word == "mod")
                    && declaration.ends_with('{')
            });
        if opens_test_module {
            let indent = lines[declaration].len() - lines[declaration].trim_start().len();
            let mut end = index + 2;
            while end < lines.len() {
                let candidate = lines[end];
                let candidate_indent = candidate.len() - candidate.trim_start().len();
                if candidate.trim() == "}" && candidate_indent == indent {
                    break;
                }
                end += 1;
            }
            index = end + 1;
            continue;
        }
        kept.push(line);
        index += 1;
    }
    kept.join("\n")
}

/// The production text of every source file under `src`, minus test fixtures.
fn production_sources() -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root];
    let mut combined = String::new();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("the source tree is readable") {
            let path = entry.expect("a readable directory entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name == "tests") {
                    continue;
                }
                pending.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            if path.file_name().is_some_and(|name| name == "tests.rs") {
                continue;
            }
            combined.push_str(&production_only(&path.to_string_lossy()));
        }
    }
    combined
}
