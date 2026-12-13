//! The island/Sanctum switch with only the minimap to tell (place_vote.rs).

use std::time::{Duration, Instant};

use alogs_sanctum::place_vote::PlaceVote;

fn at(t0: Instant, s: f64) -> Instant {
    t0 + Duration::from_secs_f64(s)
}

/// A player's report on 1.0.3 (a game log that names no area): the place it showed, switched on every single fix,
/// 70 times in about 4 minutes. (seconds from the first switch, true = the island)
const SWITCHES_103: &[(f64, bool)] = &[
    (0.000, true), (43.709, false), (45.851, true), (46.521, false), (50.098, true), (50.847, false), (52.003, true),
    (56.720, false), (56.824, true), (59.016, false), (59.141, true), (95.737, false), (95.873, true), (97.787, false),
    (98.043, true), (98.121, false), (98.256, true), (99.410, false), (99.464, true), (100.154, false), (101.498, true),
    (102.319, false), (103.588, true), (103.736, false), (103.865, true), (104.757, false), (105.354, true),
    (105.432, false), (105.569, true), (105.705, false), (105.830, true), (105.902, false), (114.651, true),
    (114.932, false), (115.124, true), (115.270, false), (115.566, true), (116.667, false), (120.970, true),
    (125.372, false), (127.529, true), (137.861, false), (138.767, true), (139.044, false), (139.101, true),
    (140.537, false), (141.334, true), (145.087, false), (161.325, true), (163.244, false), (175.175, true),
    (188.737, false), (188.758, true), (195.118, false), (195.214, true), (197.842, false), (198.022, true),
    (198.102, false), (198.226, true), (198.302, false), (198.370, true), (198.437, false), (198.505, true),
    (198.573, false), (200.142, true), (200.199, false), (200.285, true), (200.740, false), (200.874, true),
    (201.079, false),
];

/// 1.0.3 switched on every fix, so every fix between two switches was for the place it showed: the report's fixes
/// again, `per_s` a second (the run's tracking ran 4 to 15 a second). Returns the times the vote switched.
fn replay(per_s: f64) -> Vec<f64> {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    let mut on_island = true;
    let mut switched = Vec::new();
    let end = SWITCHES_103.last().unwrap().0 + 5.0;
    for (i, &(from, island)) in SWITCHES_103.iter().enumerate() {
        let to = SWITCHES_103.get(i + 1).map_or(end, |n| n.0);
        let mut s = from;
        while s < to {
            if vote.fix(island, on_island, at(t0, s)) {
                on_island = island;
                switched.push(s);
            }
            s += 1.0 / per_s;
        }
    }
    switched
}

#[test]
fn the_reports_look_alike_fixes_switch_seldom_and_never_back_and_forth() {
    for per_s in [4.0, 8.0, 15.0] {
        let switched = replay(per_s);
        assert!(switched.len() <= 10, "{per_s}/s: {} switches (1.0.3 made 70)", switched.len());
        for w in switched.windows(2) {
            assert!(w[1] - w[0] >= 2.0, "{per_s}/s: switched at {:.2} s and back at {:.2} s", w[0], w[1]);
        }
    }
}

#[test]
fn the_other_place_winning_a_while_changes_it() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    // walked into a Sanctum: Sanctum fixes about four a second
    assert!(!vote.fix(false, true, at(t0, 0.0)));
    assert!(!vote.fix(false, true, at(t0, 0.25)));
    assert!(!vote.fix(false, true, at(t0, 0.5)));
    assert!(!vote.fix(false, true, at(t0, 0.75)), "not yet a second");
    assert!(vote.fix(false, true, at(t0, 1.0)), "a second of Sanctum fixes: in the Sanctum");
}

#[test]
fn sparse_fixes_still_switch() {
    // fixes 3 s apart (as far apart as the report's logged fixes): the second one switches
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    assert!(!vote.fix(true, false, at(t0, 0.0)));
    assert!(vote.fix(true, false, at(t0, 3.0)));
}

#[test]
fn a_look_alike_now_and_then_does_not_hold_the_switch_off() {
    // on the island for real, shown in the Sanctum, one Sanctum look-alike in every four fixes (8 a second)
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    let mut switched_at = None;
    for i in 0..40 {
        let island = i % 4 != 3;
        if vote.fix(island, false, at(t0, i as f64 / 8.0)) {
            switched_at = Some(i as f64 / 8.0);
            break;
        }
    }
    let s = switched_at.expect("never switched to the island");
    assert!((1.0..=1.5).contains(&s), "switched at {s} s");
}

#[test]
fn half_and_half_switches_nothing() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    for i in 0..200 {
        assert!(!vote.fix(i % 2 == 0, true, at(t0, i as f64 * 0.07)), "switched at fix {i}");
    }
}


/// The owner: "whenever it loses the map it defaults to the beach map". In a Sanctum, the island tracker (still
/// following from the island) took the minimap's island-like patches for the island, most of all once the Sanctum's
/// layout was lost (no Sanctum fixes left to outvote it): the island map came back. Once off the island, local island
/// fixes never switch back, however many; only strong evidence does.
#[test]
fn after_leaving_the_island_local_island_fixes_never_bring_the_island_map_back() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    // into a Sanctum by its minimap
    let mut on_island = true;
    for i in 0..20 {
        if vote.fix(false, on_island, at(t0, i as f64 * 0.1)) {
            on_island = false;
        }
    }
    assert!(!on_island, "the Sanctum's minimap fixes put the player in the Sanctum");
    assert!(vote.island_needs_proof());
    // the layout is lost: only island look-alikes now, 15 a second for 30 s
    for i in 0..450 {
        assert!(!vote.fix(true, false, at(t0, 2.0 + i as f64 / 15.0)), "a local island fix switched to the island map");
    }
    // a whole-island search confirmed by local tracking (or a portal icon, an arrival spot): the island again
    vote.confirmed_island();
    assert!(!vote.island_needs_proof());
}

#[test]
fn the_game_log_or_the_minimap_streak_leaving_the_island_needs_proof_too() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    vote.left_island();
    for i in 0..60 {
        assert!(!vote.fix(true, false, at(t0, i as f64 * 0.1)));
    }
    // a new run starts afresh
    vote.clear();
    assert!(!vote.island_needs_proof());
}

/// A player's report on 1.0.5: "After alt tabbing map gets stuck". The game was out of front 12.75 s (the Alt-Tab
/// switcher); 50 ms after it came back a whole-island search on the old picture passed and the island map stayed up in
/// a Sanctum. Nothing may put the player on the island while the game is out of front, nor in the first second back.
#[test]
fn no_island_search_while_alt_tabbed_or_just_back() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    vote.game_in_front(at(t0, 0.0));
    assert!(vote.island_search_allowed(at(t0, 0.0)), "in front all along: searches run");
    vote.game_left_front();
    assert!(!vote.island_search_allowed(at(t0, 5.0)), "alt-tabbed");
    vote.game_in_front(at(t0, 12.75));
    assert!(!vote.island_search_allowed(at(t0, 12.80)), "50 ms back: the old picture");
    assert!(!vote.island_search_allowed(at(t0, 13.5)));
    vote.game_in_front(at(t0, 13.6)); // each tick says so; the return time stays
    assert!(vote.island_search_allowed(at(t0, 13.75)), "a second back");
}

#[test]
fn a_new_run_keeps_knowing_the_game_is_out_of_front() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    vote.game_left_front();
    vote.clear();
    assert!(!vote.island_search_allowed(at(t0, 1.0)));
}

/// The same report: after the wrong island, every frame of the Sanctum's minimap looked island-like, so its Sanctum
/// match never ran and the island map stayed. Now the match runs once a second on the island anyway; replayed as that
/// report's frames (island fixes 15 a second, a Sanctum check each second that matches), the player is back in the
/// Sanctum at the third check, 2 s in, whatever the island fixes say.
#[test]
fn sanctum_checks_on_the_island_end_a_wrong_island() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    vote.confirmed_island(); // the wrong island, as the report had it
    let mut back_at = None;
    for i in 0..150 {
        let s = i as f64 / 15.0;
        vote.fix(true, true, at(t0, s));
        if i % 15 == 0 && vote.sanctum_check(true, at(t0, s)) {
            back_at = Some(s);
            break;
        }
    }
    assert_eq!(back_at, Some(2.0), "back in the Sanctum at the third check");
    assert!(vote.island_needs_proof(), "and back on the island only by strong evidence");
}

#[test]
fn a_sanctum_look_alike_now_and_then_on_the_island_changes_nothing() {
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    // on the island for real: a check matches now and then, never three in a row
    for i in 0..60 {
        let matched = i % 3 == 0 || i % 7 == 0;
        assert!(!vote.sanctum_check(matched, at(t0, i as f64)), "switched at check {i}");
    }
    // two in a row 1 s apart, then a long pause: the count starts again
    assert!(!vote.sanctum_check(true, at(t0, 100.0)));
    assert!(!vote.sanctum_check(true, at(t0, 101.0)));
    assert!(!vote.sanctum_check(true, at(t0, 110.0)));
}

#[test]
fn a_sanctum_match_keeps_the_island_out_for_a_moment() {
    // the report (1.0.6): in a Sanctum, the Sanctum's layout matched at 0.75+ about every second while near-tie island
    // searches and a blue-door icon kept putting the island map up
    let t0 = Instant::now();
    let mut vote = PlaceVote::default();
    assert!(!vote.island_vetoed(t0), "no Sanctum match yet");
    vote.sanctum_matched(t0);
    assert!(vote.island_vetoed(at(t0, 0.5)));
    assert!(vote.island_vetoed(at(t0, 1.4)));
    assert!(!vote.island_vetoed(at(t0, 1.6)), "out on the island for real, the Sanctum stops matching: no veto");
    // matches about once a second: the island stays out the whole time
    for i in 1..30 {
        vote.sanctum_matched(at(t0, i as f64));
        assert!(vote.island_vetoed(at(t0, i as f64 + 0.9)));
    }
    vote.clear();
    assert!(!vote.island_vetoed(at(t0, 29.5)), "a new run forgets it");
}

#[test]
fn in_a_sanctum_only_a_clear_island_hit_counts() {
    use alogs_sanctum::place_vote::clear_island_win;
    // the report's near ties inside Sanctums
    assert!(!clear_island_win(0.58, 0.56));
    assert!(!clear_island_win(0.59, 0.58));
    assert!(!clear_island_win(0.86, 0.83));
    // island hits that were the island
    assert!(clear_island_win(0.82, 0.64));
    assert!(clear_island_win(0.81, 0.66));
    assert!(clear_island_win(0.88, 0.65));
}
