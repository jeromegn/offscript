//! The host's locale services (crates/intl-host), through the
//! `ferroscript:intl` `locale_op` import.

use alloc::string::String;
use alloc::vec::Vec;

#[link(wasm_import_module = "ferroscript:intl")]
unsafe extern "C" {
    /// Run locale service `op` on the UTF-8 `input`; write the UTF-8 result
    /// to `out` if it fits in `capacity` bytes. Returns the result's length
    /// (which may exceed `capacity`), or -1 when the service fails.
    #[link_name = "locale_op"]
    fn host_locale_op(op: u32, input: *const u8, length: usize, out: *mut u8, capacity: usize) -> i32;
}

/// CanonicalizeUnicodeLocaleId of a structurally valid tag.
pub(crate) const CANONICALIZE: u32 = 0;
/// The default locale.
pub(crate) const DEFAULT_LOCALE: u32 = 1;
/// BestAvailableLocale of a tag without extensions.
pub(crate) const BEST_AVAILABLE: u32 = 2;
/// The likely subtags of a tag (Intl.Locale.prototype.maximize).
pub(crate) const MAXIMIZE: u32 = 3;
/// The tag without likely subtags (Intl.Locale.prototype.minimize).
pub(crate) const MINIMIZE: u32 = 4;
/// A named time zone's identifier with its case corrected.
pub(crate) const TIME_ZONE: u32 = 5;
/// `name\x1Eepoch_ms`: the zone's UTC offset in seconds then.
pub(crate) const TIME_ZONE_OFFSET: u32 = 6;

/// Run a locale service; `None` when it fails.
pub(crate) fn locale_op(op: u32, input: &str) -> Option<String> {
    let mut out: Vec<u8> = Vec::with_capacity(64);
    loop {
        // SAFETY: the host writes at most `capacity` bytes to `out`.
        let length = unsafe { host_locale_op(op, input.as_ptr(), input.len(), out.as_mut_ptr(), out.capacity()) };
        if length < 0 {
            return None;
        }
        let length = length as usize;
        if length <= out.capacity() {
            // SAFETY: the host wrote `length` bytes.
            unsafe { out.set_len(length) };
            return String::from_utf8(out).ok();
        }
        out.reserve_exact(length);
    }
}
