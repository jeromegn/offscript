//! Optional per-thread work budget used by the browser's untrusted HTML patterns.
use std::cell::Cell;
std::thread_local! {static REMAINING:Cell<Option<usize>>=const {Cell::new(None)}; static DEADLINE:Cell<Option<std::time::Instant>>=const {Cell::new(None)}; static EXHAUSTED:Cell<bool>=const {Cell::new(false)};}
pub(crate) fn step() -> bool {
    REMAINING.with(|budget| match budget.get() {
        None => true,
        Some(0) => {
            EXHAUSTED.with(|e| e.set(true));
            false
        }
        Some(n) => {
            if n & 1023 == 0
                && DEADLINE.with(|d| d.get().is_some_and(|t| std::time::Instant::now() >= t))
            {
                EXHAUSTED.with(|e| e.set(true));
                return false;
            }
            budget.set(Some(n - 1));
            true
        }
    })
}
pub(crate) fn exhausted() -> bool {
    EXHAUSTED.with(Cell::get)
}

pub(crate) fn run<T>(limit: usize, f: impl FnOnce() -> T) -> Result<T, ()> {
    struct Restore(Option<usize>, bool, Option<std::time::Instant>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REMAINING.with(|b| b.set(self.0));
            EXHAUSTED.with(|e| e.set(self.1));
            DEADLINE.with(|d| d.set(self.2));
        }
    }
    let _guard = Restore(
        REMAINING.with(|b| b.replace(Some(limit))),
        EXHAUSTED.with(|e| e.replace(false)),
        DEADLINE.with(|d| {
            d.replace(Some(
                std::time::Instant::now() + std::time::Duration::from_millis(50),
            ))
        }),
    );
    let value = f();
    if exhausted() {
        Err(())
    } else {
        Ok(value)
    }
}
