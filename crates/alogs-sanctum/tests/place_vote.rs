//! The island/Sanctum switch with only the minimap to tell (place_vote.rs).

use std::time::{Duration, Instant};

use alogs_sanctum::place_vote::PlaceVote;

fn at(t0: Instant, s: f64) -> Instant {
    t0 + Duration::from_secs_f64(s)
}

/// A player's report (1.0.3, a game log that names no area): the map flipped between the island and the Sanctum 70
/// times in about 4 minutes, up to several times a second. Each flip was one fix for the other place. Replayed (seconds
/// from the first flip, true = an island fix), the place never changes.
#[test]
fn look_alike_fixes_back_and_forth_never_flip_the_place() {
    let t0 = Instant::now();
    // the flips logged at 20:19:44.0 to 20:19:50.0, then 20:18:04.6 to 20:18:14.8, each as the fix that caused it
    let flips: &[(f64, bool)] = &[
        (0.000, false), (0.096, true), (2.724, false), (2.904, true), (2.984, false), (3.108, true), (3.184, false),
        (3.252, true), (3.319, false), (3.387, true), (3.455, false), (5.024, true), (5.081, false), (5.167, true),
        (5.622, false), (5.756, true), (5.961, false),
        (100.000, false), (100.136, true), (102.050, false), (102.306, true), (102.384, false), (102.519, true),
        (103.673, false), (103.727, true), (104.417, false), (105.761, true), (106.582, false), (107.851, true),
        (107.999, false), (108.128, true), (109.020, false), (109.617, true), (109.695, false), (109.832, true),
        (109.968, false), (110.093, true), (110.165, false),
    ];
    let mut vote = PlaceVote::default();
    let on_island = true;
    for &(s, island) in flips {
        assert!(!vote.fix(island, on_island, at(t0, s)), "a single fix at {s} s changed the place");
    }
}

#[test]
fn the_other_place_winning_a_while_changes_it() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    // walked into a Sanctum: Sanctum fixes about three a second
    assert!(!vote.fix(false, true, at(t0, 0.0)));
    assert!(!vote.fix(false, true, at(t0, 0.35)));
    assert!(!vote.fix(false, true, at(t0, 0.7)), "three fixes, but not yet a second");
    assert!(vote.fix(false, true, at(t0, 1.05)), "a second of Sanctum fixes: in the Sanctum");
    // and out again
    assert!(!vote.fix(true, false, at(t0, 5.0)));
    assert!(!vote.fix(true, false, at(t0, 5.4)));
    assert!(vote.fix(true, false, at(t0, 6.0)));
}

#[test]
fn a_fix_for_the_place_shown_starts_the_count_again() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    vote.fix(false, true, at(t0, 0.0));
    vote.fix(false, true, at(t0, 0.5));
    vote.fix(true, true, at(t0, 0.9)); // the island again
    assert!(!vote.fix(false, true, at(t0, 1.2)));
    assert!(!vote.fix(false, true, at(t0, 1.6)));
    assert!(!vote.fix(false, true, at(t0, 2.0)), "only 0.8 s since the count started again");
    assert!(vote.fix(false, true, at(t0, 2.3)));
}

#[test]
fn a_long_pause_starts_the_count_again() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    vote.fix(false, true, at(t0, 0.0));
    vote.fix(false, true, at(t0, 0.5));
    assert!(!vote.fix(false, true, at(t0, 5.0)), "two fixes 4.5 s before don't count");
}
