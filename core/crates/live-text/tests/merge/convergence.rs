use std::panic::catch_unwind;

use crate::world::run;

fn run_all(seeds: impl Iterator<Item = u64>) {
    let (mut runs, mut batches, mut empty, mut refused, mut crashes, mut marks) = (0, 0, 0, 0, 0, 0);
    for seed in seeds {
        let outcome = catch_unwind(|| run(seed))
            .unwrap_or_else(|_| panic!("seed {seed} failed. Run it alone with LIVE_TEXT_SEED={seed}"));
        runs += 1;
        batches += outcome.batches;
        empty += outcome.empty;
        refused += outcome.refused;
        crashes += outcome.crashes;
        marks += outcome.marks;
    }
    println!("{runs} runs: {batches} batches, {empty} empty, {refused} refused, {marks} marks, {crashes} crashes");
    if runs >= 100 {
        assert!(
            empty > 0 && refused > 0 && crashes > 0 && marks > 0,
            "a case never came up"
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
