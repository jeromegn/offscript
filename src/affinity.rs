//! CPU placement for HTTP guest threads (docs/http-runtime.md).
//!
//! Schedulers like to keep the threads of one process on one last-level cache.
//! Workers that need the CPUs of several caches then queue on one of them while
//! the others idle, for seconds at a time. Spread them over the caches instead,
//! and leave the choice among the CPUs of a cache to the scheduler.
//!
//! That choice can go wrong too: two busy workers share a CPU for milliseconds
//! while another idles, and every connection of both waits. If the process was
//! given exactly one CPU per worker, the standalone runner assigns them.
//!
//! A new thread inherits the CPU mask of the thread that creates it. A pinned
//! guest therefore starts shared or parallel helpers inside [`unpinned`], so
//! that they keep the CPUs the process was given. If an operator changes the
//! CPUs of a guest thread, that choice replaces the placement.
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(not(target_os = "linux"))]
use other as platform;
pub(crate) use platform::{Placement, unpinned};

/// One placement per worker, or none where the scheduler needs no help.
/// `OFFSCRIPT_HTTP_AFFINITY=1` gives each worker its own CPU, 0 none.
///
/// Only the standalone runner takes [`one_cpu_each`] as a request for the
/// former. Elsewhere, compiler threads need the same CPUs during warmup.
pub(crate) fn http_placements(workers: usize) -> anyhow::Result<Vec<Placement>> {
    let placements = match std::env::var("OFFSCRIPT_HTTP_AFFINITY").as_deref() {
        Ok("0") => Vec::new(),
        Ok("1") => platform::placements(workers)?,
        _ if cfg!(offscript_compact) && platform::restricted_to(workers) => platform::placements(workers)?,
        _ => platform::cache_placements(workers),
    };
    if placements.is_empty() { return Ok(placements); }
    // Wasmtime's global compiler pool starts on first use, which could be on a
    // pinned guest. Start it here, with every allowed CPU. The standalone
    // runner has no compiler.
    #[cfg(not(offscript_compact))]
    rayon::current_num_threads();
    Ok(placements)
}

/// Whether an operator or container chose `allowed` of the host's `online` CPUs
/// (a kernel CPU list) so that several workers have exactly one each. A process
/// that may use the whole host shares it, so the scheduler keeps the choice.
#[cfg(target_os = "linux")]
fn one_cpu_each(workers: usize, allowed: usize, online: &str) -> bool {
    let count = |range: &str| {
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        Some((last.parse::<usize>().ok()? + 1).saturating_sub(first.parse().ok()?))
    };
    let online: Option<usize> = online.trim().split(',').map(count).sum();
    workers > 1 && allowed == workers && online.is_some_and(|online| allowed < online)
}

/// Group `cpus` by the name of their last-level cache.
#[cfg(target_os = "linux")]
fn by_cache(cpus: impl Iterator<Item = usize>, cache: impl Fn(usize) -> Option<String>) -> Option<Vec<Vec<usize>>> {
    let mut caches: Vec<(String, Vec<usize>)> = Vec::new();
    for cpu in cpus {
        let name = cache(cpu)?;
        match caches.iter_mut().find(|(known, _)| *known == name) {
            Some((_, members)) => members.push(cpu),
            None => caches.push((name, vec![cpu])),
        }
    }
    Some(caches.into_iter().map(|(_, members)| members).collect())
}

/// The cache of each worker: always the one with the most CPUs per worker.
/// Empty if the workers fit into one.
#[cfg(target_os = "linux")]
fn spread(workers: usize, caches: &[Vec<usize>]) -> Vec<usize> {
    if caches.len() < 2 || caches.iter().any(|cpus| cpus.len() >= workers) { return Vec::new(); }
    let mut load = vec![0usize; caches.len()];
    (0..workers).map(|_| {
        // a/b > c/d, without rounding; the first of equals.
        let better = |a: usize, b: usize| caches[a].len() * (load[b] + 1) > caches[b].len() * (load[a] + 1);
        let best = (1..caches.len()).fold(0, |best, next| if better(next, best) { next } else { best });
        load[best] += 1;
        best
    }).collect()
}

#[cfg(target_os = "linux")]
mod linux {
    use anyhow::Context;
    use std::{cell::Cell, io, mem::size_of};

    #[derive(Clone, Copy)]
    pub(crate) struct Placement {
        allowed: libc::cpu_set_t,
        own: libc::cpu_set_t,
    }

    // Keep two large cpu_set_t masks only for workers that request pinning.
    thread_local! { static PINNED: Cell<Option<Box<Placement>>> = const { Cell::new(None) }; }

    fn apply(set: &libc::cpu_set_t) -> io::Result<()> {
        // SAFETY: the kernel reads one initialized set for the calling thread.
        match unsafe { libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), set) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// The calling thread's CPUs.
    pub(super) fn current() -> io::Result<libc::cpu_set_t> {
        // SAFETY: an all-zero set is valid, and the kernel writes at most its size.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            match libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) {
                0 => Ok(set),
                _ => Err(io::Error::last_os_error()),
            }
        }
    }

    /// Move the calling thread from one set to another. False if it was not on
    /// the first, because its CPUs were changed from outside.
    fn exchange(from: &libc::cpu_set_t, to: &libc::cpu_set_t) -> bool {
        // SAFETY: both sets are initialized.
        current().is_ok_and(|now| unsafe { libc::CPU_EQUAL(&now, from) }) && apply(to).is_ok()
    }

    pub(super) fn placements(workers: usize) -> anyhow::Result<Vec<Placement>> {
        let allowed = current().context("OFFSCRIPT_HTTP_AFFINITY could not read the allowed CPUs")?;
        // SAFETY: an all-zero set is valid, and the indices are below CPU_SETSIZE.
        let cpus: Vec<_> = unsafe {
            (0..libc::CPU_SETSIZE as usize)
                .filter(|&cpu| libc::CPU_ISSET(cpu, &allowed))
                .map(|cpu| {
                    let mut own: libc::cpu_set_t = std::mem::zeroed();
                    libc::CPU_SET(cpu, &mut own);
                    Placement { allowed, own }
                })
                .collect()
        };
        anyhow::ensure!(
            cpus.len() == workers,
            "OFFSCRIPT_HTTP_AFFINITY=1 needs exactly one allowed CPU per worker, but {} CPU(s) are \
             allowed for {workers} worker(s). Choose the CPUs with taskset or change --workers",
            cpus.len()
        );
        Ok(cpus)
    }

    /// See [`super::one_cpu_each`]. False if the CPUs are not known.
    pub(super) fn restricted_to(workers: usize) -> bool {
        // SAFETY: the set is initialized.
        let Ok(allowed) = current().map(|set| unsafe { libc::CPU_COUNT(&set) } as usize) else { return false };
        std::fs::read_to_string("/sys/devices/system/cpu/online")
            .is_ok_and(|online| super::one_cpu_each(workers, allowed, &online))
    }

    /// A cache for each of `workers`, in proportion to its CPUs. Empty if one
    /// cache has a CPU for every worker, or if that is not known.
    pub(super) fn cache_placements(workers: usize) -> Vec<Placement> {
        let Ok(allowed) = current() else { return Vec::new() };
        // SAFETY: the index is below CPU_SETSIZE.
        let cpus = (0..libc::CPU_SETSIZE as usize).filter(|&cpu| unsafe { libc::CPU_ISSET(cpu, &allowed) });
        let cache = |cpu| std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{cpu}/cache/index3/shared_cpu_list")).ok();
        let Some(caches) = super::by_cache(cpus, cache) else { return Vec::new() };
        super::spread(workers, &caches).into_iter().map(|cache| {
            // SAFETY: an all-zero set is valid, and the indices are as above.
            let own = unsafe {
                let mut own: libc::cpu_set_t = std::mem::zeroed();
                for &cpu in &caches[cache] { libc::CPU_SET(cpu, &mut own); }
                own
            };
            Placement { allowed, own }
        }).collect()
    }

    impl Placement {
        /// Move the calling guest thread to its own CPUs.
        pub(crate) fn pin(self) -> io::Result<()> {
            apply(&self.own)?;
            PINNED.set(Some(Box::new(self)));
            Ok(())
        }

        /// Give a helper thread that a pinned guest started every allowed CPU.
        pub(crate) fn release(&self) {
            let _ = apply(&self.allowed);
        }
    }

    /// Run `work` with every allowed CPU, then return a placed guest to its
    /// own. If its CPUs were changed from outside, before or during `work`,
    /// leave them and forget the placement. Other threads pay one thread-local
    /// read.
    pub(crate) fn unpinned<T>(work: impl FnOnce() -> T) -> T {
        struct Repin(Option<Box<Placement>>);
        impl Drop for Repin {
            fn drop(&mut self) {
                if let Some(placement) = self.0.take() {
                    if exchange(&placement.allowed, &placement.own) { PINNED.set(Some(placement)); }
                }
            }
        }
        let _repin = Repin(PINNED.take().filter(|placement| exchange(&placement.own, &placement.allowed)));
        work()
    }
}

#[cfg(not(target_os = "linux"))]
mod other {
    #[derive(Clone, Copy)]
    pub(crate) enum Placement {}

    pub(super) fn placements(_: usize) -> anyhow::Result<Vec<Placement>> {
        anyhow::bail!("OFFSCRIPT_HTTP_AFFINITY=1 requires Linux")
    }

    pub(super) fn restricted_to(_: usize) -> bool { false }

    pub(super) fn cache_placements(_: usize) -> Vec<Placement> { Vec::new() }

    impl Placement {
        pub(crate) fn pin(self) -> std::io::Result<()> { match self {} }
        pub(crate) fn release(self) { match self {} }
    }

    pub(crate) fn unpinned<T>(work: impl FnOnce() -> T) -> T { work() }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;
    use std::mem::size_of;

    /// The calling thread's CPUs, as the kernel reports them.
    pub(crate) fn allowed() -> String {
        let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
        status.lines().find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
            .unwrap().trim().to_owned()
    }

    /// Run `work` on a thread pinned to the last allowed CPU. It receives the
    /// mask that the thread had before.
    pub(crate) fn on_pinned_thread(work: impl FnOnce(String) + Send + 'static) {
        std::thread::spawn(move || {
            let before = allowed();
            let cpus = std::thread::available_parallelism().unwrap().get();
            // A CPU quota can lower that count below the affinity mask.
            let Ok(placements) = platform::placements(cpus) else { return };
            placements.last().unwrap().pin().unwrap();
            assert!(allowed().parse::<usize>().is_ok(), "one CPU, not {}", allowed());
            work(before);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn workers_spread_over_caches_only_if_one_is_too_small() {
        let caches = |cpus: &[usize]| by_cache(cpus.iter().copied(), |cpu| Some(if cpu % 16 < 8 { "0-7,16-23" } else { "8-15,24-31" }.into())).unwrap();
        // Two CPUs of each cache and four workers.
        assert_eq!(caches(&[6, 7, 8, 9]), [[6, 7], [8, 9]]);
        assert_eq!(spread(4, &caches(&[6, 7, 8, 9])), [0, 1, 0, 1]);
        assert_eq!(spread(5, &caches(&[6, 7, 8, 9])), [0, 1, 0, 1, 0]);
        // In proportion to unequal parts.
        assert_eq!(spread(4, &caches(&[5, 6, 7, 8])), [0, 0, 0, 1]);
        assert_eq!(spread(8, &caches(&[5, 6, 7, 8])).iter().filter(|&&cache| cache == 1).count(), 2);
        // One cache has room for all, or there is only one, or none is known.
        assert!(spread(2, &caches(&[6, 7, 8, 9])).is_empty());
        assert!(spread(16, &caches(&(0..32).collect::<Vec<_>>())).is_empty());
        assert!(spread(4, &caches(&[0, 1])).is_empty());
        assert!(spread(4, &[]).is_empty());
        assert!(by_cache(0..2, |_| None).is_none());
    }

    #[test]
    fn only_a_restriction_to_one_cpu_per_worker_assigns_them() {
        assert!(one_cpu_each(4, 4, "0-31\n"));
        assert!(one_cpu_each(2, 2, "0,2,4-5\n"));
        // Too few or too many CPUs, a single worker, or the whole host.
        assert!(!one_cpu_each(4, 3, "0-31"));
        assert!(!one_cpu_each(4, 8, "0-31"));
        assert!(!one_cpu_each(1, 1, "0-31"));
        assert!(!one_cpu_each(4, 4, "0-3"));
        assert!(!one_cpu_each(4, 4, "0,2,4-5"));
        // Not a CPU list.
        assert!(!one_cpu_each(4, 4, ""));
        assert!(!one_cpu_each(4, 4, "0-x"));
    }

    #[test]
    fn worker_count_must_match_the_allowed_cpus() {
        let error = platform::placements(libc::CPU_SETSIZE as usize + 1).err().unwrap();
        let error = error.to_string();
        assert!(error.contains("exactly one allowed CPU per worker") && error.contains("taskset"), "{error}");
    }

    #[test]
    fn helpers_of_a_pinned_guest_keep_every_allowed_cpu() {
        on_pinned_thread(|before| {
            let own = allowed();
            let inherited = || std::thread::spawn(allowed).join().unwrap();
            assert_eq!(inherited(), own);
            assert_eq!(unpinned(|| unpinned(inherited)), before);
            assert_eq!(allowed(), own);
            // Unwinding returns the guest to its CPU too.
            assert!(std::panic::catch_unwind(|| unpinned::<()>(|| std::panic::resume_unwind(Box::new(())))).is_err());
            assert_eq!(allowed(), own);
            let masks = crate::parallel::with_threads(2, || crate::parallel::map(vec![(), ()], |()| allowed()));
            assert_eq!(masks.unwrap(), [before.clone(), before.clone()]);
            assert_eq!(crate::target::on_compiler_thread("affinity", |_| Ok::<_, anyhow::Error>(allowed())).unwrap(), before);
            assert_eq!(allowed(), own);
        });
    }

    #[test]
    fn cpus_set_from_outside_replace_the_placement() {
        // As `taskset -p` does: only the kernel knows of the change.
        fn set(cpu: usize) -> String {
            // SAFETY: an all-zero set is valid, the index is in it, and the kernel reads one set.
            unsafe {
                let mut one: libc::cpu_set_t = std::mem::zeroed();
                libc::CPU_SET(cpu, &mut one);
                assert_eq!(libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &one), 0);
            }
            allowed()
        }
        let first = platform::current().unwrap();
        // SAFETY: the index is below CPU_SETSIZE.
        let first = (0..libc::CPU_SETSIZE as usize).find(|&cpu| unsafe { libc::CPU_ISSET(cpu, &first) }).unwrap();
        on_pinned_thread(move |_| {
            if allowed() == first.to_string() { return; } // One CPU.
            let chosen = set(first);
            assert_eq!(unpinned(allowed), chosen);
            assert_eq!(allowed(), chosen);
        });
        on_pinned_thread(move |before| {
            if allowed() == first.to_string() { return; }
            let chosen = unpinned(|| { assert_eq!(allowed(), before); set(first) });
            assert_eq!(allowed(), chosen);
            assert_eq!(unpinned(allowed), chosen);
        });
    }
}
