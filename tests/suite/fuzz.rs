//! Fuzz tests: properties that hold for whatever requests, Reddit and pasted
//! credentials carry.
//!
//! With the other tests, each property checks its recorded examples and then a
//! fixed set of generated inputs: the seed never changes, so a pull request
//! can't fail on an input that an earlier run happened not to draw. Under
//! dev/fuzz/run.sh, FUZZTIME (a duration such as 10s or 2m) checks each property
//! for that long instead, from new seeds.
//!
//! A failure reports the smallest input it could be shrunk to, and the
//! FUZZ_SEED that finds it again. Add the input to the property's examples with
//! the fix, and it runs with the other tests from then on. When FUZZ_FAILURES
//! names a folder, each report is also written there, for CI to keep.
mod api_whitelist;
mod credentials;
mod reddit_requests;
mod redirects;

use proptest::strategy::Strategy;
use proptest::test_runner::{Config, RngAlgorithm, TestError, TestRng, TestRunner};
use std::fmt::Debug;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const REGULAR_SEED: u64 = 20261105;
/// How many inputs a seed generates.
const CASES: u32 = 200;

fn read_duration(text: &str) -> Duration {
    let units = regex::Regex::new(r"^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$").unwrap();
    let parts = units.captures(text.trim()).filter(|_| !text.trim().is_empty());
    let parts = parts.unwrap_or_else(|| panic!("FUZZTIME must be a duration such as 30s or 2m, not {text:?}"));
    let part = |index: usize| parts.get(index).map_or(0, |part| part.as_str().parse::<u64>().unwrap());
    Duration::from_secs((part(1) * 60 + part(2)) * 60 + part(3))
}

/// Checks that a property, which panics when it doesn't hold, holds for the
/// examples and for generated inputs.
fn check<S: Strategy>(name: &str, examples: Vec<S::Value>, inputs: S, property: impl Fn(S::Value)) {
    examples.into_iter().for_each(&property);
    let setting = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let end = setting("FUZZTIME").map(|time| Instant::now() + read_duration(&time));
    let replayed = setting("FUZZ_SEED").map(|seed| seed.parse().expect("FUZZ_SEED is a number"));
    loop {
        let fresh = || u64::from_le_bytes(reddont::crypto::random_bytes());
        let seed: u64 = replayed.unwrap_or_else(|| if end.is_some() { fresh() } else { REGULAR_SEED });
        if let Err(failure) = check_seed(seed, &inputs, &property) {
            let report = format!("{name}: {failure}\nFind it again with FUZZ_SEED={seed}.\n");
            if let Some(folder) = setting("FUZZ_FAILURES").map(PathBuf::from) {
                std::fs::create_dir_all(&folder).unwrap();
                std::fs::write(folder.join(format!("{}.txt", name.replace(' ', "-"))), &report).unwrap();
            }
            panic!("{report}");
        }
        if replayed.is_some() || end.is_none_or(|end| Instant::now() >= end) {
            return;
        }
    }
}

/// Checks the inputs one seed generates. The error has the smallest that fails.
fn check_seed<S: Strategy>(seed: u64, inputs: &S, property: &impl Fn(S::Value)) -> Result<(), String>
where
    S::Value: Debug,
{
    let config = Config { cases: CASES, failure_persistence: None, ..Config::default() };
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&seed.to_le_bytes());
    let mut runner = TestRunner::new_with_rng(config, TestRng::from_seed(RngAlgorithm::ChaCha, &bytes));
    let checked = runner.run(inputs, |input| {
        property(input);
        Ok(())
    });
    checked.map_err(|error| match error {
        TestError::Fail(reason, input) => format!("fails for {input:?}\n{reason}"),
        TestError::Abort(reason) => reason.to_string(),
    })
}

/// Pieces of text put together in any order.
fn assembled(pieces: &'static [&'static str], most: usize) -> impl Strategy<Value = String> {
    let piece = proptest::sample::select(pieces);
    proptest::collection::vec(piece, 0..=most).prop_map(|pieces| pieces.concat())
}

#[test]
fn a_failure_reports_the_smallest_input_and_a_seed_that_finds_it_again() {
    let is_small = |number: u32| assert!(number < 1000, "too large");
    let found = check_seed(7, &proptest::num::u32::ANY, &is_small).unwrap_err();
    assert_eq!(found, "fails for 1000\ntoo large");
    assert_eq!(check_seed(7, &proptest::num::u32::ANY, &is_small).unwrap_err(), found);
}

#[test]
fn fuzz_times_are_durations() {
    for (text, seconds) in [("10s", 10), ("2m", 120), ("1h1m1s", 3661)] {
        assert_eq!(read_duration(text), Duration::from_secs(seconds));
    }
    for text in ["", "10", "soon"] {
        assert!(std::panic::catch_unwind(|| read_duration(text)).is_err(), "{text}");
    }
}
