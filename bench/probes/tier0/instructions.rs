//! Retired user instructions on the calling Linux thread.
use anyhow::{Result, ensure};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

pub struct Instructions(OwnedFd);

impl Instructions {
    pub fn open() -> Result<Self> {
        Self::open_with_children(false)
    }

    /// Include descendants created after opening, including compiler threads.
    pub fn open_with_children(inherit: bool) -> Result<Self> {
        let mut attr = [0u64; 8];
        attr[0] = 64u64 << 32;
        attr[1] = 1; // PERF_COUNT_HW_INSTRUCTIONS
        attr[5] = (u64::from(inherit) << 1) | (1 << 5) | (1 << 6); // exclude kernel and hypervisor
        #[cfg(not(target_os = "linux"))]
        {
            let _ = attr;
            anyhow::bail!("instruction counting needs Linux perf_event_open");
        }
        #[cfg(target_os = "linux")]
        {
            let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 8) };
            ensure!(
                fd >= 0,
                "perf_event_open: {}",
                std::io::Error::last_os_error()
            );
            Ok(Self(unsafe { OwnedFd::from_raw_fd(fd as i32) }))
        }
    }

    pub fn read(&self) -> u64 {
        let mut bytes = [0; 8];
        assert_eq!(
            unsafe { libc::read(self.0.as_raw_fd(), bytes.as_mut_ptr().cast(), 8) },
            8
        );
        u64::from_ne_bytes(bytes)
    }
}
