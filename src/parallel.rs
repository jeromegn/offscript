//! Bounded compiler work over detached, owned function bodies. Results retain
//! source order; only immutable analysis is borrowed by the worker threads.
use std::sync::Mutex;
#[cfg(test)]
thread_local! { static OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) }; }

#[cfg(test)]
pub(crate) fn with_threads<T>(count: usize, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<usize>);
    impl Drop for Reset { fn drop(&mut self) { OVERRIDE.set(self.0); } }
    let _reset = Reset(OVERRIDE.replace(Some(count)));
    work()
}

pub(crate) fn threads() -> usize {
    #[cfg(test)]
    if let Some(count) = OVERRIDE.get() { return count.clamp(1, 8); }
    std::env::var("FERROSCRIPT_COMPILER_THREADS").ok().and_then(|n| n.parse().ok())
        .unwrap_or(1usize).clamp(1, 8)
}

#[cfg(test)]
mod tests {
    #[test]
    fn scheduling_preserves_input_order() {
        super::with_threads(4, || {
            let result = super::map((0..100).collect(), |n| { if n % 7 == 0 { std::thread::yield_now(); } n * n }).unwrap();
            assert_eq!(result, (0..100).map(|n| n*n).collect::<Vec<_>>());
        });
    }
}

pub(crate) fn map<T: Send, U: Send>(jobs: Vec<T>, work: impl Fn(T) -> U + Sync) -> anyhow::Result<Vec<U>> {
    let count = threads().min(jobs.len());
    if count <= 1 { return Ok(jobs.into_iter().map(work).collect()); }
    let jobs = Mutex::new(jobs.into_iter().enumerate());
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..count {
            let (jobs, work) = (&jobs, &work);
            let handle = std::thread::Builder::new().name("ferro-pass".into()).stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, move || {
                    let mut done = Vec::new();
                    loop {
                        let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).next();
                        let Some((index, job)) = next else { break };
                        done.push((index, work(job)));
                    }
                    done
                });
            match handle { Ok(handle) => handles.push(handle), Err(_) => break }
        }
        let mut done = Vec::new();
        if handles.is_empty() {
            loop {
                let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).next();
                let Some((index, job)) = next else { break };
                done.push((index, work(job)));
            }
        }
        for handle in handles { done.extend(handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))); }
        done.sort_unstable_by_key(|(index, _)| *index);
        Ok(done.into_iter().map(|(_, item)| item).collect())
    })
}
