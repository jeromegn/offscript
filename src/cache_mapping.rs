//! Guarded immutable cache views expose bytes, never borrowed UTF-8.
use anyhow::{Context, Result, ensure};
use std::fs::File;

pub(crate) enum CacheView {
    Owned(Vec<u8>),
    Mapped(GuardedMapping),
}
impl CacheView {
    #[cfg(not(unix))]
    pub(crate) fn read(mut file: &File, offset: u64, len: usize) -> Result<Self> {
        use std::io::{Read, Seek, SeekFrom};
        let mut bytes = vec![0; len];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut bytes).context("cache record truncated")?;
        Ok(Self::Owned(bytes))
    }
    #[cfg(unix)]
    pub(crate) fn read(file: &File, offset: u64, len: usize) -> Result<Self> {
        let mut bytes = Vec::with_capacity(len);
        while bytes.len() < len {
            let done = bytes.len();
            let count = match rustix::io::pread(
                file,
                &mut bytes.spare_capacity_mut()[..len - done],
                offset + done as u64,
            ) {
                Ok((written, _)) => written.len(),
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            };
            ensure!(count != 0, "cache record truncated");
            // pread initialized exactly these bytes.
            unsafe {
                bytes.set_len(done + count);
            }
        }
        Ok(Self::Owned(bytes))
    }
    pub(crate) fn map_or_read(file: &File, offset: u64, len: usize) -> Result<Self> {
        if len != 0
            && let Ok(view) = GuardedMapping::map(file, offset, len)
        {
            return Ok(Self::Mapped(view));
        }
        Self::read(file, offset, len)
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Self::Owned(bytes) => bytes,
            Self::Mapped(view) => view.bytes(),
        }
    }
    /// Diagnostic A/B: this header will be fully parsed. Unsupported kernels
    /// fall back to normal demand paging; correctness never depends on advice.
    pub(crate) fn populate(&self) {
        #[cfg(target_os = "linux")]
        if let Self::Mapped(view) = self {
            let _ = unsafe { libc::madvise(view.ptr, view.len, libc::MADV_POPULATE_READ) };
        }
    }
    pub(crate) fn is_mapped(&self) -> bool {
        matches!(self, Self::Mapped(_))
    }
    /// Drop decoder-only PTEs, retaining the immutable view and its guard.
    pub(crate) fn retain_pages(&self, range: std::ops::Range<usize>) {
        #[cfg(not(target_os = "linux"))]
        let _ = range;
        #[cfg(target_os = "linux")]
        if let Self::Mapped(view) = self {
            let page = rustix::param::page_size();
            let start = range.start / page * page;
            let end = range.end.next_multiple_of(page).min(view.len);
            for (offset, len) in [(0, start), (end, view.len.saturating_sub(end))] {
                if len != 0 {
                    let _ = unsafe {
                        rustix::mm::madvise(
                            view.ptr.byte_add(offset),
                            len,
                            rustix::mm::Advice::LinuxDontNeed,
                        )
                    };
                }
            }
        }
    }
    pub(crate) fn intact(&self) -> Result<()> {
        match self {
            Self::Owned(_) => Ok(()),
            Self::Mapped(view) => view.intact(),
        }
    }
}

pub(crate) struct GuardedMapping {
    ptr: *mut std::ffi::c_void,
    len: usize,
    end: u64,
    file: File,
    guard: Option<wasmtime::OffscriptFileMappingGuard>,
}
// Only raw byte views are exposed. Published private records are immutable;
// truncation is repaired and poisoned, then checked before use of results.
unsafe impl Send for GuardedMapping {}
unsafe impl Sync for GuardedMapping {}
impl GuardedMapping {
    #[cfg(not(unix))]
    pub(crate) fn map(_: &File, _: u64, _: usize) -> Result<Self> {
        anyhow::bail!("cache byte mappings need Unix")
    }
    #[cfg(unix)]
    pub(crate) fn map(file: &File, offset: u64, len: usize) -> Result<Self> {
        let end = offset
            .checked_add(len as u64)
            .context("cache mapping overflow")?;
        let meta = file.metadata()?;
        ensure!(
            len != 0 && len <= isize::MAX as usize && meta.is_file() && end <= meta.len(),
            "cache record truncated"
        );
        let file = file.try_clone()?;
        // A fresh read-only private mapping. New views are not used until
        // their signal guard has been registered successfully.
        let ptr = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                len,
                rustix::mm::ProtFlags::READ,
                rustix::mm::MapFlags::PRIVATE,
                &file,
                offset,
            )
        }?;
        let guard = unsafe { wasmtime::OffscriptFileMappingGuard::new(ptr.cast(), len) };
        if guard.is_none() {
            let _ = unsafe { rustix::mm::munmap(ptr, len) };
            anyhow::bail!("cache byte mapping protection unavailable");
        }
        Ok(Self {
            ptr,
            len,
            end,
            file,
            guard,
        })
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        // Non-null readable bytes while the guarded mapping is alive.
        unsafe { std::slice::from_raw_parts(self.ptr.cast(), self.len) }
    }
    pub(crate) fn intact(&self) -> Result<()> {
        ensure!(
            !self.damaged() && self.file.metadata()?.len() >= self.end,
            "cache file truncated while mapped"
        );
        Ok(())
    }
    pub(crate) fn damaged(&self) -> bool {
        self.guard.as_ref().is_some_and(|guard| guard.damaged())
    }
}
impl Drop for GuardedMapping {
    fn drop(&mut self) {
        // The registry must never name an unmapped/reused address range.
        drop(self.guard.take());
        #[cfg(unix)]
        let _ = unsafe { rustix::mm::munmap(self.ptr, self.len) };
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn cache_byte_mapping_exhaustion_uses_owned_fallback() {
        // Isolate the process-global registry from parallel placed-data tests.
        const CHILD: &str = "OFFSCRIPT_TEST_CACHE_GUARD_EXHAUSTION";
        if std::env::var_os(CHILD).is_none() {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "cache_mapping::tests::cache_byte_mapping_exhaustion_uses_owned_fallback",
                        "--nocapture"
                    ])
                    .env(CHILD, "1")
                    .status()
                    .unwrap()
                    .success()
            );
            return;
        }
        let path = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("cache-guard-full-{}", std::process::id()));
        std::fs::write(&path, vec![0x5a; 16384]).unwrap();
        let file = File::open(&path).unwrap();
        let mut guards = Vec::new();
        while let Ok(view) = GuardedMapping::map(&file, 0, 16384) {
            guards.push(view);
            assert!(guards.len() <= 256, "registry must be bounded");
        }
        assert!(!guards.is_empty());
        let fallback = CacheView::map_or_read(&file, 0, 16384).unwrap();
        assert!(!fallback.is_mapped());
        assert!(fallback.bytes().iter().all(|&byte| byte == 0x5a));
        fallback.intact().unwrap();
        drop(guards);
        assert!(CacheView::map_or_read(&file, 0, 16384).unwrap().is_mapped());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cache_byte_mapping_replacement_truncation_zero_and_validation() {
        let root = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("cache-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir(&root).unwrap();
        let path = root.join("record");
        std::fs::write(&path, vec![0x5a; 16384]).unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let view = GuardedMapping::map(&file, 0, 16384).unwrap();
        std::fs::write(root.join("new"), vec![0x61; 16384]).unwrap();
        std::fs::rename(root.join("new"), &path).unwrap();
        assert_eq!(view.bytes()[8192], 0x5a);
        view.intact().unwrap();
        assert_eq!(std::fs::read(&path).unwrap()[8192], 0x61);
        file.set_len(4096).unwrap();
        assert_eq!(view.bytes()[8192], 0);
        assert!(view.damaged());
        assert!(view.intact().is_err());
        drop(view);
        file.set_len(0).unwrap();
        assert!(CacheView::map_or_read(&file, 0, 1).is_err());
        assert!(
            CacheView::map_or_read(&file, 0, 0)
                .unwrap()
                .bytes()
                .is_empty()
        );
        // A valid mapping does not make a malformed record valid.
        let file = File::open(&path).unwrap();
        let bad = CacheView::map_or_read(&file, 0, 16384).unwrap();
        assert!(postcard::from_bytes::<bool>(&bad.bytes()[..1]).is_err());
        drop(bad);
        // An offset view protects the data-validation alias too. A partial
        // last-page truncation may not raise SIGBUS: fstat must reject it.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let offset = CacheView::Mapped(GuardedMapping::map(&file, 4096, 8192).unwrap());
        file.set_len(4096 + 17).unwrap();
        offset.populate(); // EFAULT/unsupported advice still uses guarded reads.
        assert_eq!(offset.bytes()[16], 0x61);
        assert_eq!(offset.bytes()[18], 0);
        assert!(offset.intact().is_err());
        assert_eq!(offset.bytes()[4096], 0);
        assert!(matches!(&offset, CacheView::Mapped(view) if view.damaged()));
        drop(offset);
        std::fs::remove_dir_all(root).unwrap();
    }
}
