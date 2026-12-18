//! Counts of the loader's own work: the steps of its schema walks, the patterns compiled, and
//! the pattern matches and the bytes of text they read. Tests bound work by these counts instead
//! of by elapsed time, so a loaded machine cannot fail a bound. The counts exist only in this
//! crate's tests and with the `test-hooks` feature; otherwise counting does nothing.

#[cfg(any(test, feature = "test-hooks"))]
mod counts {
    use std::cell::Cell;
    thread_local! {
        pub(super) static STEPS: Cell<u64> = const { Cell::new(0) };
        pub(super) static PATTERN_COMPILES: Cell<u64> = const { Cell::new(0) };
        pub(super) static MATCHES: Cell<u64> = const { Cell::new(0) };
        pub(super) static MATCHED_BYTES: Cell<u64> = const { Cell::new(0) };
    }
}

/// One position visited by a schema walk.
#[inline]
pub(crate) fn step() {
    #[cfg(any(test, feature = "test-hooks"))]
    counts::STEPS.with(|c| c.set(c.get() + 1));
}

/// One pattern compiled, or refused while compiling.
#[inline]
pub(crate) fn pattern_compiled() {
    #[cfg(any(test, feature = "test-hooks"))]
    counts::PATTERN_COMPILES.with(|c| c.set(c.get() + 1));
}

/// One pattern match against `bytes` bytes of text.
#[inline]
pub(crate) fn matched(bytes: usize) {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        counts::MATCHES.with(|c| c.set(c.get() + 1));
        counts::MATCHED_BYTES.with(|c| c.set(c.get() + bytes as u64));
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = bytes;
}

/// The loader's work on this thread so far.
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Positions that the loader's schema walks visited.
    pub steps: u64,
    /// Patterns compiled, a refused one included.
    pub pattern_compiles: u64,
    /// Pattern matches.
    pub matches: u64,
    /// Bytes of text that the pattern matches read.
    pub matched_bytes: u64,
}

/// The loader's work on this thread so far.
#[cfg(any(test, feature = "test-hooks"))]
pub fn counts() -> Counts {
    Counts {
        steps: counts::STEPS.get(),
        pattern_compiles: counts::PATTERN_COMPILES.get(),
        matches: counts::MATCHES.get(),
        matched_bytes: counts::MATCHED_BYTES.get(),
    }
}
