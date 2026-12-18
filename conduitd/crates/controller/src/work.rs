//! Counts of the schema work a transition does: the steps of the controller's and the loader's
//! own walks, the environments prepared, the validators the provider compiled and the errors it
//! returned, the patterns compiled, and the pattern matches. Tests bound work by these counts at
//! two or more sizes instead of by elapsed time, so a loaded machine cannot fail a bound, and
//! the step is still pure. The counts exist only in this crate's tests and with the `test-hooks`
//! feature; otherwise counting does nothing.

#[cfg(any(test, feature = "test-hooks"))]
mod counts {
    use std::cell::Cell;
    thread_local! {
        pub(super) static STEPS: Cell<u64> = const { Cell::new(0) };
        pub(super) static PREPARATIONS: Cell<u64> = const { Cell::new(0) };
        pub(super) static COMPILES: Cell<u64> = const { Cell::new(0) };
        pub(super) static COMPILED: Cell<u64> = const { Cell::new(0) };
        pub(super) static ERRORS: Cell<u64> = const { Cell::new(0) };
    }
}

#[cfg(any(test, feature = "test-hooks"))]
fn add(counter: &'static std::thread::LocalKey<std::cell::Cell<u64>>, n: u64) {
    counter.with(|c| c.set(c.get() + n));
}

/// One position visited by one of the controller's schema walks.
#[inline]
pub(crate) fn step() {
    #[cfg(any(test, feature = "test-hooks"))]
    add(&counts::STEPS, 1);
}

/// One environment prepared for a check: its contracts specialized and a registry built.
#[inline]
pub(crate) fn preparation() {
    #[cfg(any(test, feature = "test-hooks"))]
    add(&counts::PREPARATIONS, 1);
}

/// One validator compiled by the provider.
#[inline]
pub(crate) fn compile() {
    #[cfg(any(test, feature = "test-hooks"))]
    add(&counts::COMPILES, 1);
}

/// Schema positions a validator the provider compiled can reach, counted by `reach` only where
/// the counts are kept: the size of what the provider compiles, which elapsed time showed.
/// The walk that counts them is not the controller's work, so its steps are not kept.
#[inline]
pub(crate) fn compiled(reach: impl FnOnce() -> u64) {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        let steps = counts::STEPS.get();
        let positions = reach();
        counts::STEPS.set(steps);
        add(&counts::COMPILED, positions);
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = reach;
}

/// One error received from the provider, with the errors of discarded alternatives it holds,
/// counted by `size` only where the counts are kept.
#[inline]
pub(crate) fn error(size: impl FnOnce() -> u64) {
    #[cfg(any(test, feature = "test-hooks"))]
    add(&counts::ERRORS, size());
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = size;
}

/// Work counted on this thread.
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Positions that the controller's and the loader's schema walks visited.
    pub steps: u64,
    /// Environments prepared for a check.
    pub preparations: u64,
    /// Validators the provider compiled.
    pub compiles: u64,
    /// Schema positions those validators can reach.
    pub compiled: u64,
    /// Errors received from the provider, with the errors of discarded alternatives they hold.
    pub errors: u64,
    /// Patterns compiled, a refused one included.
    pub pattern_compiles: u64,
    /// Pattern matches.
    pub matches: u64,
    /// Bytes of text that the pattern matches read.
    pub matched_bytes: u64,
}

#[cfg(any(test, feature = "test-hooks"))]
impl Work {
    fn now() -> Self {
        #[cfg(feature = "test-hooks")]
        let loader = conduit_loader::work::counts();
        #[cfg(not(feature = "test-hooks"))]
        let loader = LoaderCounts::default();
        Self {
            steps: counts::STEPS.get() + loader.steps,
            preparations: counts::PREPARATIONS.get(),
            compiles: counts::COMPILES.get(),
            compiled: counts::COMPILED.get(),
            errors: counts::ERRORS.get(),
            pattern_compiles: loader.pattern_compiles,
            matches: loader.matches,
            matched_bytes: loader.matched_bytes,
        }
    }

    /// The counts by name, for a bound that holds each of them.
    pub fn named(&self) -> [(&'static str, u64); 8] {
        [
            ("steps", self.steps),
            ("preparations", self.preparations),
            ("compiles", self.compiles),
            ("compiled positions", self.compiled),
            ("errors", self.errors),
            ("pattern compiles", self.pattern_compiles),
            ("matches", self.matches),
            ("matched bytes", self.matched_bytes),
        ]
    }
}

/// Without the loader's feature its counts are not kept.
#[cfg(all(test, not(feature = "test-hooks")))]
#[derive(Default)]
struct LoaderCounts {
    steps: u64,
    pattern_compiles: u64,
    matches: u64,
    matched_bytes: u64,
}

/// `run`'s result and the work it did on this thread.
#[cfg(any(test, feature = "test-hooks"))]
pub fn counted<T>(run: impl FnOnce() -> T) -> (T, Work) {
    let before = Work::now();
    let result = run();
    let after = Work::now();
    let work = Work {
        steps: after.steps - before.steps,
        preparations: after.preparations - before.preparations,
        compiles: after.compiles - before.compiles,
        compiled: after.compiled - before.compiled,
        errors: after.errors - before.errors,
        pattern_compiles: after.pattern_compiles - before.pattern_compiles,
        matches: after.matches - before.matches,
        matched_bytes: after.matched_bytes - before.matched_bytes,
    };
    (result, work)
}
