//! Waits that grow and vary at random, for a client that lost a race and has
//! to try again.
//!
//! Each wait is a random length from zero up to a ceiling, every length with
//! the same chance. The ceiling starts at `base`, grows by `factor` after
//! every wait and never passes `cap`. A success calls [`Backoff::reset`], so the next conflict
//! starts small again.
//!
//! The randomness only spreads writers apart in time. It protects nothing, so
//! it comes from the standard library's per-process random hash keys and
//! needs no crate of its own.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Backoff {
    base: u64,
    factor: u64,
    cap: u64,
    ceiling: u64,
    waits: u32,
    state: u64,
}

impl Backoff {
    /// One whose draws differ on every run.
    pub fn new(base: Duration, factor: u32, cap: Duration) -> Self {
        let seed = RandomState::new().build_hasher().finish();
        Self::seeded(base, factor, cap, seed)
    }

    /// One whose draws repeat for the same `seed`, for tests.
    pub(crate) fn seeded(base: Duration, factor: u32, cap: Duration, seed: u64) -> Self {
        let cap = nanos(cap);
        let base = nanos(base).min(cap);
        Self {
            base,
            factor: u64::from(factor.max(1)),
            cap,
            ceiling: base,
            waits: 0,
            state: seed,
        }
    }

    /// The longest the next wait can be.
    pub fn ceiling(&self) -> Duration {
        Duration::from_nanos(self.ceiling)
    }

    /// How many waits have been drawn since the last reset.
    pub fn waits(&self) -> u32 {
        self.waits
    }

    /// Draws the next wait and raises the ceiling for the one after it.
    pub fn next_wait(&mut self) -> Duration {
        let span = u128::from(self.ceiling) + 1;
        let drawn = (u128::from(self.next_random()) * span) >> 64;
        self.waits = self.waits.saturating_add(1);
        self.ceiling = self.ceiling.saturating_mul(self.factor).min(self.cap);
        Duration::from_nanos(drawn as u64)
    }

    /// Goes back to the first ceiling, after a success.
    pub fn reset(&mut self) {
        self.ceiling = self.base;
        self.waits = 0;
    }

    /// One step of a 64-bit mixing generator.
    fn next_random(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Duration = Duration::from_millis(5);
    const CAP: Duration = Duration::from_millis(200);

    fn backoff(seed: u64) -> Backoff {
        Backoff::seeded(BASE, 2, CAP, seed)
    }

    #[test]
    fn every_wait_is_within_its_ceiling() {
        let mut backoff = backoff(1);
        for _ in 0..1000 {
            let ceiling = backoff.ceiling();
            assert!(backoff.next_wait() <= ceiling);
        }
    }

    #[test]
    fn the_ceiling_grows_until_the_cap() {
        let mut backoff = backoff(2);
        let mut seen = Vec::new();
        for _ in 0..8 {
            seen.push(backoff.ceiling().as_millis());
            backoff.next_wait();
        }
        assert_eq!(seen, [5, 10, 20, 40, 80, 160, 200, 200]);
    }

    #[test]
    fn a_wait_never_passes_the_cap() {
        let mut backoff = backoff(3);
        for _ in 0..10_000 {
            assert!(backoff.next_wait() <= CAP);
        }
    }

    #[test]
    fn the_draws_cover_the_whole_range() {
        let mut low = false;
        let mut high = false;
        let mut distinct = std::collections::BTreeSet::new();
        for seed in 0..64 {
            let mut backoff = Backoff::seeded(BASE, 1, BASE, seed);
            let wait = backoff.next_wait();
            low |= wait < BASE / 4;
            high |= wait > BASE * 3 / 4;
            distinct.insert(wait);
        }
        assert!(low && high);
        assert!(distinct.len() > 32);
    }

    #[test]
    fn a_seed_repeats_its_draws_and_another_changes_them() {
        let draws = |seed| {
            let mut backoff = backoff(seed);
            (0..16).map(|_| backoff.next_wait()).collect::<Vec<_>>()
        };
        assert_eq!(draws(7), draws(7));
        assert_ne!(draws(7), draws(8));
    }

    #[test]
    fn a_reset_starts_the_growth_again() {
        let mut backoff = backoff(4);
        for _ in 0..6 {
            backoff.next_wait();
        }
        assert_eq!(backoff.waits(), 6);
        assert!(backoff.ceiling() > BASE);
        backoff.reset();
        assert_eq!(backoff.waits(), 0);
        assert_eq!(backoff.ceiling(), BASE);
    }

    #[test]
    fn a_base_above_the_cap_starts_at_the_cap() {
        let backoff = Backoff::seeded(CAP * 2, 2, CAP, 5);
        assert_eq!(backoff.ceiling(), CAP);
    }

    #[test]
    fn huge_inputs_do_not_overflow() {
        let mut backoff = Backoff::seeded(Duration::MAX, u32::MAX, Duration::MAX, 6);
        for _ in 0..4 {
            backoff.next_wait();
        }
        assert!(backoff.ceiling() > Duration::ZERO);
    }

    #[test]
    fn a_fresh_backoff_draws_other_waits_each_time() {
        let draws = || {
            let mut backoff = Backoff::new(BASE, 2, CAP);
            (0..16).map(|_| backoff.next_wait()).collect::<Vec<_>>()
        };
        assert_ne!(draws(), draws());
    }
}
