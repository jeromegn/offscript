//! The compiler is a guest. Only the envelope crosses the host trust boundary.
//! Instructions, names and offsets inside the payload stay opaque to Rust.
use super::{Host, error};
use anyhow::{Context, Result, ensure};
use std::sync::Arc;
use wasmtime::{Instance, Store, Val};

const HEADER: usize = 12 * size_of::<u32>();

pub(super) struct Record {
    bytes: Vec<u8>,
    pub(super) source: Arc<str>,
    pub(super) identity: u64,
    pub(super) root: i32,
    start: u32,
    end: u32,
    globals: [(&'static str, i32); 10],
}

impl Record {
    pub(super) fn parse(mut bytes: Vec<u8>, trusted_start: u32) -> Result<Self> {
        let header = bytes.get(..HEADER).context("short compiler response")?;
        let word =
            |i: usize| u32::from_le_bytes(header[i * 4..i * 4 + 4].try_into().unwrap()) as u64;
        let (start, root, directory, count, length, scratch) =
            (word(0), word(1), word(2), word(3), word(4), word(5));
        let (names, index, slots, name_count) = (word(6), word(7), word(8), word(9));
        let identity = word(10) | word(11) << 32;
        // Do arithmetic in u64 before narrowing to signed Wasm offsets.
        let end = start + length;
        ensure!(
            start == u64::from(trusted_start)
                && scratch == crate::units::SCRATCH_BYTES as u64
                && end + scratch <= i32::MAX as u64
                && HEADER as u64 + length <= bytes.len() as u64
                && root >= start
                && root + 4 <= names
                && directory >= start
                && count > 0
                && directory + count * 4 <= names
                && names + 4 + name_count * 8 == index
                && slots == 2 * name_count.max(1)
                && index + slots * 8 == end,
            "invalid compiler record layout"
        );
        let n = HEADER + (names - start) as usize;
        ensure!(
            bytes[n..n + 4] == (name_count as u32).to_le_bytes(),
            "invalid name table"
        );
        let split = HEADER + length as usize;
        let source = Arc::from(std::str::from_utf8(&bytes[split..])?);
        bytes.truncate(split);
        bytes.shrink_to_fit();
        Ok(Self {
            bytes,
            source,
            identity,
            root: root as i32,
            start: trusted_start,
            end: (end + scratch) as u32,
            globals: [
                ("global/free_memory_offset", end as i32),
                ("global/fs_scratch_end", (end + scratch) as i32),
                ("global/fs_unit_data_start", start as i32),
                ("global/fs_unit_names", names as i32),
                ("global/fs_unit_index_offset", index as i32),
                ("global/fs_unit_index_size", slots as i32),
                ("global/fs_unit_index_count", name_count as i32),
                ("global/fs_tier0_policy_threshold", -1),
                ("global/fs_tier0_directory", directory as i32),
                ("global/fs_tier0_count", count as i32),
            ],
        })
    }

    pub(super) fn install(&self, store: &mut Store<Host>, instance: Instance) -> Result<()> {
        let memory = instance
            .get_memory(&mut *store, "memory")
            .context("missing runtime memory")?;
        let end = self.end as usize;
        let start = self.start as usize;
        let grow = end
            .saturating_sub(memory.data_size(&*store))
            .div_ceil(65536);
        if grow != 0 {
            memory
                .grow(&mut *store, grow as u64)
                .map_err(|cause| super::setup_error(store, cause))?;
        }
        memory.write(&mut *store, start, &self.bytes[HEADER..])?;
        for (name, value) in self.globals {
            instance
                .get_global(&mut *store, name)
                .context(name)?
                .set(&mut *store, Val::I32(value))
                .map_err(error)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_truncated_or_displaced_compiler_data() {
        let header: [u32; 12] = [
            128,
            128,
            132,
            1,
            28,
            crate::units::SCRATCH_BYTES as u32,
            136,
            140,
            2,
            0,
            0,
            0,
        ];
        let mut record = header.map(u32::to_le_bytes).as_flattened().to_vec();
        record.resize(HEADER + 28, 0);
        Record::parse(record.clone(), 128).unwrap();
        for n in 0..record.len() {
            assert!(Record::parse(record[..n].to_vec(), 128).is_err());
        }
        for i in 0..10 {
            let mut bad = record.clone();
            bad[i * 4..i * 4 + 4].fill(255);
            assert!(Record::parse(bad, 128).is_err());
        }
        assert!(Record::parse(record, 129).is_err());
    }
}
