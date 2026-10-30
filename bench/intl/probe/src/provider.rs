//! A `BufferProvider` whose payloads come from the host (docs/intl.md,
//! "Host-provided data").
//!
//! A request is the marker's 32-bit id hash and the data identifier
//! (`locale`, then `\x1E` and the marker attributes if any). The host resolves
//! locale fallback itself and answers with one postcard payload, which is
//! copied once into a buffer that the deserialized structs borrow from (ICU4X
//! data structs are zero-copy). Payloads are cached by request; the cache is
//! bounded by entries and bytes, and an evicted payload stays alive only as
//! long as a formatter still holds it.

use super::Global;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use icu_provider::buf::{BufferFormat, BufferMarker};
use icu_provider::prelude::*;
use writeable::Writeable;

#[link(wasm_import_module = "ferroscript:intl")]
unsafe extern "C" {
    /// Find the payload for (marker, identifier) after locale fallback.
    /// Returns its length, -1 if the host has no such marker, -2 if no locale
    /// in the identifier's fallback chain has data. `flags` bit 0 asks for a
    /// prefix match of the marker attributes.
    #[link_name = "data_len"]
    fn host_data_len(marker: u32, id: *const u8, id_len: usize, flags: u32) -> i32;
    /// Copy the payload found by the last `data_len` to `dst`.
    #[link_name = "data_read"]
    fn host_data_read(dst: *mut u8);
}

const CACHE_ENTRIES: usize = 32;
const CACHE_BYTES: usize = 256 * 1024;

struct Entry {
    marker: u32,
    id: String,
    payload: DataPayload<BufferMarker>,
    bytes: usize,
}

static CACHE: Global<Vec<Entry>> = Global(UnsafeCell::new(Vec::new()));

pub(crate) fn clear() {
    // SAFETY: see Global.
    unsafe { (*CACHE.0.get()).clear() };
}

pub struct HostProvider;

impl DynamicDataProvider<BufferMarker> for HostProvider {
    fn load_data(
        &self,
        marker: DataMarkerInfo,
        req: DataRequest,
    ) -> Result<DataResponse<BufferMarker>, DataError> {
        let hash = u32::from_le_bytes(marker.id.hashed().to_bytes());
        let mut id = String::new();
        let _ = req.id.locale.write_to(&mut id);
        if !req.id.marker_attributes.is_empty() {
            id.push('\x1e');
            id.push_str(req.id.marker_attributes.as_str());
        }
        let mut metadata = DataResponseMetadata::default();
        metadata.buffer_format = Some(BufferFormat::Postcard1);

        // SAFETY: see Global.
        let cache = unsafe { &mut *CACHE.0.get() };
        if let Some(index) = cache.iter().position(|entry| entry.marker == hash && entry.id == id) {
            let entry = cache.remove(index);
            let payload = entry.payload.clone();
            cache.push(entry);
            return Ok(DataResponse { metadata, payload });
        }

        let flags = u32::from(req.metadata.attributes_prefix_match);
        // SAFETY: the host reads `id` within its bounds.
        let len = unsafe { host_data_len(hash, id.as_ptr(), id.len(), flags) };
        if len < 0 {
            let kind = if len == -1 {
                DataErrorKind::MarkerNotFound
            } else {
                DataErrorKind::IdentifierNotFound
            };
            return Err(kind.with_req(marker, req));
        }
        let len = len as usize;
        let mut buffer = Vec::with_capacity(len);
        // SAFETY: the host writes exactly `len` bytes, the length it reported.
        unsafe {
            host_data_read(buffer.as_mut_ptr());
            buffer.set_len(len);
        }
        let payload = DataPayload::from_owned_buffer(buffer.into_boxed_slice());

        let mut total: usize = cache.iter().map(|entry| entry.bytes).sum::<usize>() + len;
        while !cache.is_empty() && (cache.len() >= CACHE_ENTRIES || total > CACHE_BYTES) {
            total -= cache.remove(0).bytes;
        }
        if len <= CACHE_BYTES {
            cache.push(Entry { marker: hash, id, payload: payload.clone(), bytes: len });
        }
        Ok(DataResponse { metadata, payload })
    }
}
