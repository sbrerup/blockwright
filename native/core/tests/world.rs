use std::collections::BTreeMap;

use blockwright_core::blocks::{block_id, parse_state, state_id, state_of, StateId, AIR};
use blockwright_core::history::{History, Transaction};
use blockwright_core::volume::Volume;
use blockwright_core::world::{key_to_pos, pos_key, BlockBox, World, MAX_XZ, MAX_Y, MIN_Y};

fn stone() -> StateId {
    block_id("stone")
}

fn dirt() -> StateId {
    block_id("dirt")
}

fn props_of(id: StateId) -> BTreeMap<&'static str, &'static str> {
    state_of(id).props.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

// ---------------------------------------------------------------- block states

#[test]
fn fills_in_default_properties_and_gives_equal_states_the_same_id() {
    let a = parse_state("oak_stairs[facing=east]");
    let b = state_id("minecraft:oak_stairs", &[("facing", "east"), ("half", "bottom"), ("shape", "straight"), ("waterlogged", "false")]);
    assert_eq!(a, b);
    assert_eq!(props_of(a), BTreeMap::from([("facing", "east"), ("half", "bottom"), ("shape", "straight"), ("waterlogged", "false")]));
}

#[test]
fn treats_every_kind_of_air_as_empty() {
    assert_eq!(block_id("air"), AIR);
    assert_eq!(block_id("minecraft:cave_air"), AIR);
    assert_eq!(block_id("void_air"), AIR);
}

#[test]
fn keeps_blocks_it_does_not_know_with_their_properties() {
    let id = state_id("somemod:glow_brick", &[("lit", "true")]);
    assert_eq!(state_of(id).name, "somemod:glow_brick");
    assert_eq!(props_of(id), BTreeMap::from([("lit", "true")]));
    assert!(state_of(id).def.is_none());
}

// ---------------------------------------------------------------- world

#[test]
fn stores_blocks_across_chunk_borders_and_at_negative_positions() {
    let mut w = World::new();
    let cells = [[0, 0, 0], [15, 15, 15], [16, 16, 16], [-1, -1, -1], [-16, -17, -33], [1000, 200, -1000]];
    let block = |i: usize| if i % 2 == 1 { stone() } else { dirt() };
    for (i, [x, y, z]) in cells.into_iter().enumerate() {
        w.set(x, y, z, block(i));
    }
    for (i, [x, y, z]) in cells.into_iter().enumerate() {
        assert_eq!(w.get(x, y, z), block(i));
    }
    assert_eq!(w.count(), cells.len());
    assert_eq!(w.bounds(), Some(BlockBox::new([-16, -17, -1000], [1000, 200, 16])));
    w.set(1000, 200, -1000, AIR);
    assert_eq!(w.count(), cells.len() - 1);
    assert_eq!(w.bounds(), Some(BlockBox::new([-16, -17, -33], [16, 16, 16])));
}

#[test]
fn ignores_positions_outside_the_supported_range() {
    let mut w = World::new();
    w.set(MAX_XZ + 1, 0, 0, stone());
    w.set(0, MAX_Y + 1, 0, stone());
    w.set(0, MIN_Y - 1, 0, stone());
    assert_eq!(w.count(), 0);
    w.set(MAX_XZ - 1, MAX_Y, -MAX_XZ, stone());
    assert_eq!(w.get(MAX_XZ - 1, MAX_Y, -MAX_XZ), stone());
}

#[test]
fn packs_positions_into_numbers_and_back_without_loss() {
    for p in [[0, 0, 0], [-1, -1, -1], [MAX_XZ - 1, MAX_Y, -MAX_XZ], [-MAX_XZ, MIN_Y, MAX_XZ - 1], [123456, -777, -654321]] {
        assert_eq!(key_to_pos(pos_key(p[0], p[1], p[2])), p);
    }
}

#[test]
fn counts_blocks_per_state_optionally_inside_a_box() {
    let mut w = World::new();
    for x in 0..10 {
        w.set(x, 0, 0, if x < 4 { stone() } else { dirt() });
    }
    let sorted = |h: rustc_hash::FxHashMap<StateId, u64>| h.into_iter().collect::<BTreeMap<_, _>>();
    assert_eq!(sorted(w.histogram(None)), BTreeMap::from([(stone(), 4), (dirt(), 6)]));
    assert_eq!(sorted(w.histogram(Some(BlockBox::new([2, 0, 0], [5, 0, 0])))), BTreeMap::from([(stone(), 2), (dirt(), 2)]));
}

// ---------------------------------------------------------------- undo

#[test]
fn undoes_and_redoes_a_transaction_exactly() {
    let mut w = World::new();
    w.set(0, 0, 0, stone());
    let mut tx = Transaction::new("Edit");
    tx.set(&mut w, 0, 0, 0, dirt(), None);
    tx.set(&mut w, 1, 0, 0, stone(), None);
    tx.set(&mut w, 1, 0, 0, dirt(), None); // a second change of the same cell keeps the first original
    assert_eq!(w.get(0, 0, 0), dirt());
    assert_eq!(tx.original(&w, 1, 0, 0), AIR);
    tx.undo(&mut w);
    assert_eq!([w.get(0, 0, 0), w.get(1, 0, 0)], [stone(), AIR]);
    tx.redo(&mut w);
    assert_eq!([w.get(0, 0, 0), w.get(1, 0, 0)], [dirt(), dirt()]);
    assert_eq!(tx.delta(), 1);
}

#[test]
fn knows_when_nothing_really_changed() {
    let mut w = World::new();
    w.set(0, 0, 0, stone());
    let mut tx = Transaction::new("Edit");
    tx.set(&mut w, 0, 0, 0, dirt(), None);
    tx.set(&mut w, 0, 0, 0, stone(), None);
    assert!(tx.is_noop());
}

#[test]
fn drops_the_redo_steps_when_a_new_edit_is_made() {
    let mut w = World::new();
    let mut h = History::default();
    for (i, label) in ["One", "Two", "Three"].into_iter().enumerate() {
        let mut tx = Transaction::new(label);
        tx.set(&mut w, i as i32, 0, 0, stone(), None);
        h.push(tx);
    }
    h.undo(&mut w);
    h.undo(&mut w);
    assert_eq!(w.count(), 1);
    assert_eq!(h.redo_label(), Some("Two"));
    let mut tx = Transaction::new("Other");
    tx.set(&mut w, 5, 0, 0, dirt(), None);
    h.push(tx);
    assert!(!h.can_redo());
    assert_eq!(h.undo_label(), Some("Other"));
    h.undo(&mut w);
    h.undo(&mut w);
    assert_eq!(w.count(), 0);
    assert!(!h.can_undo());
}

#[test]
fn does_not_record_an_edit_that_changed_nothing() {
    let mut h = History::default();
    h.push(Transaction::new("Nothing"));
    assert!(!h.can_undo());
}

// ---------------------------------------------------------------- volume

#[test]
fn copies_a_box_out_of_the_world_and_trims_the_empty_space_around_the_blocks() {
    let mut w = World::new();
    w.set(3, 4, 5, stone());
    w.set(6, 4, 9, dirt());
    let v = Volume::from_world(&w, BlockBox::new([0, 0, 0], [9, 9, 9]));
    assert_eq!(v.size(), [10, 10, 10]);
    assert_eq!(v.count(), 2);
    let (trimmed, offset) = v.trimmed().unwrap();
    assert_eq!(offset, [3, 4, 5]);
    assert_eq!(trimmed.size(), [4, 1, 5]);
    assert_eq!(trimmed.get(0, 0, 0), stone());
    assert_eq!(trimmed.get(3, 0, 4), dirt());
    assert!(Volume::new(2, 2, 2).trimmed().is_none());
}
