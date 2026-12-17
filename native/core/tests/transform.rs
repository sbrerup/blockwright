use blockwright_core::blocks::{block_defs, block_id, parse_state, state_id, state_of, StateId};
use blockwright_core::transform::{mirror_state, rotate_state, Axis};
use blockwright_core::volume::Volume;

fn key(id: StateId) -> &'static str {
    &state_of(id).key
}

fn s(text: &str) -> StateId {
    parse_state(text)
}

const AXES: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

/// Every block with a sample of its states: the default, and states with other property values.
fn sample_states() -> Vec<StateId> {
    let mut out = Vec::new();
    let mut seed: u32 = 7;
    let mut rand = || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        seed as f64 / 4294967296.0
    };
    for def in block_defs() {
        out.push(block_id(&def.name));
        for _ in 0..3 {
            let props: Vec<(&str, &str)> =
                def.props.iter().map(|(k, values)| (k.as_str(), values[(rand() * values.len() as f64).floor() as usize].as_str())).collect();
            out.push(state_id(&def.name, &props));
        }
    }
    out
}

// ---------------------------------------------------------------- turning blocks

#[test]
fn turns_facing_clockwise_seen_from_above_north_east_south_west() {
    assert_eq!(key(rotate_state(s("oak_stairs[facing=north]"), 1)), key(s("oak_stairs[facing=east]")));
    assert_eq!(key(rotate_state(s("oak_stairs[facing=east]"), 1)), key(s("oak_stairs[facing=south]")));
    assert_eq!(key(rotate_state(s("furnace[facing=west]"), 1)), key(s("furnace[facing=north]")));
    assert_eq!(key(rotate_state(s("piston[facing=up]"), 1)), key(s("piston[facing=up]")));
    assert_eq!(key(rotate_state(s("oak_stairs[facing=north]"), 3)), key(s("oak_stairs[facing=west]")));
}

#[test]
fn turns_axes_connections_sign_rotations_and_rails() {
    assert_eq!(key(rotate_state(s("oak_log[axis=x]"), 1)), key(s("oak_log[axis=z]")));
    assert_eq!(key(rotate_state(s("oak_log[axis=y]"), 1)), key(s("oak_log[axis=y]")));
    assert_eq!(key(rotate_state(s("oak_fence[east=true]"), 1)), key(s("oak_fence[south=true]")));
    assert_eq!(key(rotate_state(s("cobblestone_wall[north=tall,east=low]"), 1)), key(s("cobblestone_wall[east=tall,south=low]")));
    assert_eq!(key(rotate_state(s("oak_sign[rotation=0]"), 1)), key(s("oak_sign[rotation=4]")));
    assert_eq!(key(rotate_state(s("oak_sign[rotation=14]"), 1)), key(s("oak_sign[rotation=2]")));
    assert_eq!(key(rotate_state(s("rail[shape=north_south]"), 1)), key(s("rail[shape=east_west]")));
    assert_eq!(key(rotate_state(s("rail[shape=ascending_north]"), 1)), key(s("rail[shape=ascending_east]")));
    assert_eq!(key(rotate_state(s("rail[shape=south_east]"), 1)), key(s("rail[shape=south_west]")));
}

#[test]
fn mirrors_facing_and_swaps_left_and_right() {
    assert_eq!(key(mirror_state(s("oak_stairs[facing=east]"), Axis::X)), key(s("oak_stairs[facing=west]")));
    assert_eq!(key(mirror_state(s("oak_stairs[facing=north]"), Axis::X)), key(s("oak_stairs[facing=north]")));
    assert_eq!(key(mirror_state(s("oak_stairs[facing=north,shape=inner_left]"), Axis::X)), key(s("oak_stairs[facing=north,shape=inner_right]")));
    assert_eq!(key(mirror_state(s("oak_door[facing=north,hinge=left]"), Axis::X)), key(s("oak_door[facing=north,hinge=right]")));
    assert_eq!(key(mirror_state(s("chest[facing=north,type=left]"), Axis::X)), key(s("chest[facing=north,type=right]")));
    assert_eq!(key(mirror_state(s("oak_fence[east=true,north=true]"), Axis::Z)), key(s("oak_fence[east=true,south=true]")));
    assert_eq!(key(mirror_state(s("oak_slab[type=bottom]"), Axis::Y)), key(s("oak_slab[type=top]")));
    assert_eq!(key(mirror_state(s("oak_stairs[half=bottom]"), Axis::Y)), key(s("oak_stairs[half=top]")));
    assert_eq!(key(mirror_state(s("piston[facing=up]"), Axis::Y)), key(s("piston[facing=down]")));
}

#[test]
fn comes_back_to_the_same_state_after_four_quarter_turns_for_every_block() {
    for id in sample_states() {
        let mut r = id;
        for _ in 0..4 {
            r = rotate_state(r, 1);
        }
        assert!(r == id, "{} became {} after four turns", key(id), key(r));
        assert_eq!(rotate_state(rotate_state(id, 3), 1), id, "{}", key(id));
        assert_eq!(rotate_state(id, 2), rotate_state(rotate_state(id, 1), 1), "{}", key(id));
    }
}

#[test]
fn comes_back_to_the_same_state_after_mirroring_twice_for_every_block() {
    for id in sample_states() {
        for axis in AXES {
            let twice = mirror_state(mirror_state(id, axis), axis);
            assert!(twice == id, "{} became {} after mirroring {axis:?} twice", key(id), key(twice));
        }
    }
}

#[test]
fn agrees_that_mirroring_both_ways_is_a_half_turn_for_every_block() {
    for id in sample_states() {
        let both = mirror_state(mirror_state(id, Axis::X), Axis::Z);
        let half = rotate_state(id, 2);
        assert!(both == half, "{}: mirrored both ways {}, half turn {}", key(id), key(both), key(half));
    }
}

// ---------------------------------------------------------------- turning a volume

fn build() -> Volume {
    let mut v = Volume::new(3, 2, 2);
    v.set(0, 0, 0, s("oak_stairs[facing=north]"));
    v.set(2, 1, 1, s("oak_log[axis=x]"));
    v.set(1, 0, 1, s("stone"));
    v
}

#[test]
fn moves_blocks_and_turns_their_states_together() {
    let r = build().rotated(1);
    assert_eq!(r.size(), [2, 2, 3]);
    // A quarter turn clockwise takes (x, z) to (-z, x): the block in the north-west corner ends up north-east.
    assert_eq!(key(r.get(1, 0, 0)), key(s("oak_stairs[facing=east]")));
    assert_eq!(key(r.get(0, 1, 2)), key(s("oak_log[axis=z]")));
    assert_eq!(key(r.get(0, 0, 1)), key(s("stone")));
}

#[test]
fn is_unchanged_after_four_turns_and_after_flipping_twice() {
    let v = build();
    let mut r = v.clone();
    for _ in 0..4 {
        r = r.rotated(1);
    }
    assert_eq!(r.data, v.data);
    assert_eq!(r.size(), v.size());
    for axis in AXES {
        assert_eq!(v.flipped(axis).flipped(axis).data, v.data);
    }
    assert_eq!(v.rotated(2).data, v.flipped(Axis::X).flipped(Axis::Z).data);
}
