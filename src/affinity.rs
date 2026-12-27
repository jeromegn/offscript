//! Opt-in CPU placement for HTTP guest threads (docs/http-runtime.md).
//!
//! A new thread inherits the CPU mask of the thread that creates it. A pinned
//! guest therefore starts shared or parallel helpers inside [`unpinned`], so
//! that they keep the CPUs the process was given.
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(not(target_os = "linux"))]
use other as platform;
pub(crate) use platform::{Placement, unpinned};

/// One placement per worker, or none unless `OFFSCRIPT_HTTP_AFFINITY=1`.
pub(crate) fn http_placements(workers: usize) -> anyhow::Result<Vec<Placement>> {
    if std::env::var("OFFSCRIPT_HTTP_AFFINITY").as_deref() != Ok("1") {
        return Ok(Vec::new());
    }
    let placements = platform::placements(workers)?;
    // Wasmtime's global compiler pool starts on first use, which could be on a
    // pinned guest. Start it here, with every allowed CPU.
    rayon::current_num_threads();
    Ok(placements)
}

#[cfg(target_os = "linux")]
mod linux {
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

    pub(super) fn placements(workers: usize) -> anyhow::Result<Vec<Placement>> {
        // SAFETY: an all-zero set is valid, and the kernel writes at most its size.
        let cpus: Vec<_> = unsafe {
            let mut allowed: libc::cpu_set_t = std::mem::zeroed();
            if libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut allowed) != 0 {
                return Err(anyhow::Error::new(io::Error::last_os_error())
                    .context("OFFSCRIPT_HTTP_AFFINITY could not read the allowed CPUs"));
            }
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

    impl Placement {
        /// Move the calling guest thread to its own CPU.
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

    /// Run `work` with every allowed CPU, then return a pinned guest to its
    /// own. Other threads pay one thread-local read.
    pub(crate) fn unpinned<T>(work: impl FnOnce() -> T) -> T {
        struct Repin(Option<Box<Placement>>);
        impl Drop for Repin {
            fn drop(&mut self) {
                if let Some(placement) = self.0.take() {
                    if apply(&placement.own).is_ok() { PINNED.set(Some(placement)); }
                }
            }
        }
        let repin = Repin(PINNED.take());
        if let Some(placement) = &repin.0 {
            placement.release();
        }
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

    impl Placement {
        pub(crate) fn pin(self) -> std::io::Result<()> { match self {} }
        pub(crate) fn release(self) { match self {} }
    }

    pub(crate) fn unpinned<T>(work: impl FnOnce() -> T) -> T { work() }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;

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
}
