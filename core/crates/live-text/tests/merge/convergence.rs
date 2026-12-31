use std::panic::catch_unwind;

use live_text::limits::MAX_BEHIND;

use crate::world::run;

fn run_all(seeds: impl Iterator<Item = u64>) {
    let (mut runs, mut batches, mut empty, mut refused, mut crashes, mut marks) = (0, 0, 0, 0, 0, 0);
    let (mut came_back, mut stopped, mut compared) = (0, 0, 0);
    for seed in seeds {
        let outcome = catch_unwind(|| run(seed))
            .unwrap_or_else(|_| panic!("seed {seed} failed. Run it alone with LIVE_TEXT_SEED={seed}"));
        runs += 1;
        batches += outcome.batches;
        empty += outcome.empty;
        refused += outcome.refused;
        crashes += outcome.crashes;
        marks += outcome.marks;
        came_back += outcome.came_back;
        stopped += outcome.stopped;
        compared += outcome.compared;
    }
    println!("{runs} runs: {batches} batches, {empty} empty, {refused} refused, {marks} marks, {crashes} crashes");
    println!("{compared} times two devices compared their texts, {came_back} own batches came back, {stopped} stops");
    if runs >= 100 {
        assert!(
            empty > 0 && refused > 0 && crashes > 0 && marks > 0 && compared > 0,
            "a case never came up"
        );
        assert_eq!(
            (came_back > 0, stopped > 0),
            (MAX_BEHIND < 500, MAX_BEHIND < 500),
            "only the small limits make batches come back"
        );
    }
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok().map(|value| value.parse().expect("a number"))
}

#[test]
fn every_device_ends_with_the_text_the_slow_version_builds() {
    match number("LIVE_TEXT_SEED") {
        Some(seed) => run_all([seed].into_iter()),
        None => run_all(0..500),
    }
}

#[test]
#[ignore = "runs for minutes: LIVE_TEXT_RUNS sets how many, LIVE_TEXT_FROM the first seed"]
fn every_device_ends_with_the_same_text_over_many_runs() {
    let from = number("LIVE_TEXT_FROM").unwrap_or(1_000_000);
    run_all(from..from + number("LIVE_TEXT_RUNS").unwrap_or(100_000));
}
