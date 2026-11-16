//! The host half of Intl (docs/intl.md).
//!
//! The engine linked into a program (crates/intl) carries no locale data.
//! It asks the host for one postcard payload per (marker, identifier)
//! through the `ferroscript:intl` imports, which src/intl.rs answers with
//! [`serve`]. The payloads are in a blob that build.rs exports from ICU4X's
//! compiled data for a default set of locales (all of them with the
//! `all-locales` feature); `serve` finds one with ICU4X's locale fallback
//! and hands out a slice of the blob, without copying or allocating.
//!
//! The locale services are here too, because the host knows which locales
//! it has: [`canonicalize`] (CanonicalizeUnicodeLocaleId with alias data),
//! [`best_available`] (BestAvailableLocale) and [`default_locale`], and the
//! time zones of the system's IANA database.

use icu_locale::{LocaleCanonicalizer, LocaleExpander};
use icu_locale_core::Locale;
use icu_locale_fallback::LocaleFallbacker;
use icu_provider::fallback::{LocaleFallbackConfig, LocaleFallbackPriority};
use icu_provider::prelude::*;
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// The exported payloads (build.rs).
static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/intl-data.bin"));
static CANONICAL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/intl-canonical.bin"));

include!(concat!(env!("OUT_DIR"), "/intl-unit-markers.rs"));

fn u32_at(at: usize) -> u32 {
    u32::from_le_bytes(BLOB[at..at + 4].try_into().unwrap())
}

/// The blob's tables: markers (16 bytes each), entries (12), payloads (8),
/// checksums (12) and available locales (8).
struct Tables {
    markers: usize,
    marker_count: usize,
    entries: usize,
    payloads: usize,
    checksums: usize,
    checksum_count: usize,
    available: usize,
    available_count: usize,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        assert_eq!(&BLOB[..4], b"FSI1", "unknown Intl data blob");
        let marker_count = u32_at(4) as usize;
        let markers = 8;
        let entries = markers + marker_count * 16 + 4;
        let entry_count = u32_at(entries - 4) as usize;
        let payloads = entries + entry_count * 12 + 4;
        let payload_count = u32_at(payloads - 4) as usize;
        let checksums = payloads + payload_count * 8 + 4;
        let checksum_count = u32_at(checksums - 4) as usize;
        let available = checksums + checksum_count * 12 + 4;
        let available_count = u32_at(available - 4) as usize;
        Tables { markers, marker_count, entries, payloads, checksums, checksum_count, available, available_count }
    })
}

/// A served payload: postcard bytes and the response's checksum, which
/// some markers' consumers require (`has_checksum`).
#[derive(Clone, Copy)]
pub struct Payload {
    pub bytes: &'static [u8],
    pub checksum: Option<u64>,
}

/// No such marker.
pub const UNKNOWN_MARKER: i32 = -1;
/// No locale in the identifier's fallback chain has data.
pub const NOT_FOUND: i32 = -2;

struct Marker {
    priority: u32,
    first: usize,
    count: usize,
}

fn marker(hash: u32) -> Option<Marker> {
    let t = tables();
    let (mut low, mut high) = (0, t.marker_count);
    while low < high {
        let mid = (low + high) / 2;
        let found = u32_at(t.markers + mid * 16);
        if found == hash {
            let at = t.markers + mid * 16;
            return Some(Marker { priority: u32_at(at + 4), first: u32_at(at + 8) as usize, count: u32_at(at + 12) as usize });
        }
        if found < hash { low = mid + 1 } else { high = mid }
    }
    None
}

fn key(entry: usize) -> &'static [u8] {
    let at = tables().entries + entry * 12;
    let offset = u32_at(at) as usize;
    &BLOB[offset..offset + u32_at(at + 4) as usize]
}

fn payload(entry: usize) -> Payload {
    let t = tables();
    let index = u32_at(t.entries + entry * 12 + 8);
    let at = t.payloads + index as usize * 8;
    let offset = u32_at(at) as usize;
    let bytes = &BLOB[offset..offset + u32_at(at + 4) as usize];
    let (mut low, mut high) = (0, t.checksum_count);
    let mut checksum = None;
    while low < high {
        let mid = (low + high) / 2;
        let at = t.checksums + mid * 12;
        let found = u32_at(at);
        if found == index {
            checksum = Some(u64::from(u32_at(at + 4)) | (u64::from(u32_at(at + 8)) << 32));
            break;
        }
        if found < index { low = mid + 1 } else { high = mid }
    }
    Payload { bytes, checksum }
}

/// The entry for `wanted` in a marker's sorted keys; with `prefix`, the
/// first key that starts with it.
fn find(marker: &Marker, wanted: &[u8], prefix: bool) -> Option<usize> {
    let (mut low, mut high) = (marker.first, marker.first + marker.count);
    while low < high {
        let mid = (low + high) / 2;
        if key(mid) < wanted { low = mid + 1 } else { high = mid }
    }
    if low < marker.first + marker.count {
        let found = key(low);
        if found == wanted || (prefix && found.starts_with(wanted)) {
            return Some(low);
        }
    }
    None
}

/// The payload for `marker` and identifier `id` (`locale`, then `\x1E` and
/// the marker attributes if any), after locale fallback. `prefix` allows a
/// prefix match of the attributes.
pub fn serve(hash: u32, id: &str, prefix: bool) -> Result<Payload, i32> {
    let result = lookup(hash, id, prefix);
    if std::env::var_os("FERROSCRIPT_INTL_TRACE").is_some() {
        eprintln!(
            "intl: marker {hash:08x} {:?}{} -> {}",
            id.replace('\x1e', "/"),
            if prefix { " (prefix)" } else { "" },
            match &result {
                Ok(payload) => format!("{} bytes", payload.bytes.len()),
                Err(UNKNOWN_MARKER) => "unknown marker".into(),
                Err(_) => "not found".into(),
            }
        );
    }
    result
}

fn lookup(hash: u32, id: &str, prefix: bool) -> Result<Payload, i32> {
    let requested_marker = marker(hash).ok_or(UNKNOWN_MARKER)?;
    let siblings = unit_marker_group(hash).map(|hashes| hashes.map(marker));
    let find_here = |wanted: &[u8]| {
        if let Some(siblings) = &siblings {
            siblings.iter().flatten().find_map(|marker| find(marker, wanted, prefix))
        } else {
            find(&requested_marker, wanted, prefix)
        }
    };
    let (locale, attributes) = id.split_once('\x1e').unwrap_or((id, ""));
    let with = |locale: &str| {
        let mut key = String::with_capacity(locale.len() + attributes.len() + 1);
        key.push_str(locale);
        if !attributes.is_empty() {
            key.push('\x1e');
            key.push_str(attributes);
        }
        key
    };
    // The request already owns the exact key. Strip an empty attribute
    // separator as before, but allocate a key only for fallback locales.
    let requested = if attributes.is_empty() { locale } else { id };
    if let Some(entry) = find_here(requested.as_bytes()) {
        return Ok(payload(entry));
    }
    let locale: DataLocale = locale.parse().map_err(|_| NOT_FOUND)?;
    let mut config = LocaleFallbackConfig::default();
    config.priority = match requested_marker.priority {
        1 => LocaleFallbackPriority::Script,
        2 => LocaleFallbackPriority::Region,
        _ => LocaleFallbackPriority::Language,
    };
    let mut chain = LocaleFallbacker::new().for_config(config).fallback_for(locale);
    loop {
        if let Some(entry) = find_here(with(&chain.get().to_string()).as_bytes()) {
            return Ok(payload(entry));
        }
        if chain.get().is_unknown() {
            return Err(NOT_FOUND);
        }
        chain.step();
    }
}

// ==== Locale services ====

fn canonicalizer() -> &'static LocaleCanonicalizer {
    static CANONICALIZER: OnceLock<LocaleCanonicalizer> = OnceLock::new();
    CANONICALIZER.get_or_init(LocaleCanonicalizer::new_extended)
}

fn expander() -> &'static LocaleExpander {
    static EXPANDER: OnceLock<LocaleExpander> = OnceLock::new();
    EXPANDER.get_or_init(LocaleExpander::new_extended)
}

/// IsStructurallyValidLanguageTag beyond what the parser checks: no
/// duplicate variant and no duplicate singleton (ECMA-402 6.2.1).
fn structurally_valid(tag: &str) -> bool {
    let mut variants = BTreeSet::new();
    let mut singletons = BTreeSet::new();
    let mut in_extension = false;
    for (index, subtag) in tag.split('-').enumerate() {
        let lower = subtag.to_ascii_lowercase();
        if subtag.len() == 1 {
            if lower == "x" {
                return true;
            }
            if !singletons.insert(lower) {
                return false;
            }
            in_extension = true;
        } else if !in_extension
            && index > 0
            && (subtag.len() >= 5 || (subtag.len() == 4 && subtag.as_bytes()[0].is_ascii_digit()))
            && !variants.insert(lower)
        {
            return false;
        }
    }
    true
}

/// CanonicalizeUnicodeLocaleId of a structurally valid tag, or `None`.
pub fn canonicalize(tag: &str) -> Option<String> {
    // Exact, build-validated canonical tags need neither parsing nor ICU alias
    // data. Other spellings, extensions and invalid input take the full path.
    if let Some(index) = available_index(tag) {
        if CANONICAL[index / 8] & (1 << (index % 8)) != 0 {
            return Some(tag.to_owned());
        }
    }
    if !tag.is_ascii() || !structurally_valid(tag) {
        return None;
    }
    let mut locale = Locale::try_from_str(tag).ok()?;
    canonicalizer().canonicalize(&mut locale);
    Some(locale.to_string())
}

/// The locales the host has data for (build.rs lists them), each also with
/// its likely region (`en` also as `en-US`, since ICU4X's data omits a
/// locale whose data equals its parent's), and a locale with a script that
/// its language does not default to also under its region alone (`zh-Hant`
/// as `zh-TW`).
fn available_index(tag: &str) -> Option<usize> {
    let t = tables();
    let (mut low, mut high) = (0, t.available_count);
    while low < high {
        let mid = (low + high) / 2;
        let at = t.available + mid * 8;
        let offset = u32_at(at) as usize;
        let found = &BLOB[offset..offset + u32_at(at + 4) as usize];
        match found.cmp(tag.as_bytes()) {
            std::cmp::Ordering::Equal => return Some(mid),
            std::cmp::Ordering::Less => low = mid + 1,
            std::cmp::Ordering::Greater => high = mid,
        }
    }
    None
}

/// BestAvailableLocale (ECMA-402 9.2.2) for a locale without extensions.
pub fn best_available(tag: &str) -> Option<String> {
    let mut candidate = tag;
    loop {
        if available_index(candidate).is_some() {
            return Some(candidate.to_string());
        }
        let mut pos = candidate.rfind('-')?;
        if pos >= 2 && candidate.as_bytes()[pos - 2] == b'-' {
            pos -= 2;
        }
        candidate = &candidate[..pos];
    }
}

static SYSTEM_LOCALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Let the default locale follow the system's (the CLI's `run`, `repl` and
/// `serve`). Other hosts, such as the Test262 executor, keep `en-US`, so
/// results do not depend on the machine.
pub fn use_system_locale() {
    SYSTEM_LOCALE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The default locale: `FERROSCRIPT_INTL_LOCALE`, else, after
/// [`use_system_locale`], the POSIX locale (`LC_ALL`, `LC_MESSAGES`, `LANG`;
/// `en_US.UTF-8` is `en-US`), if it is available; otherwise `en-US`.
pub fn default_locale() -> &'static str {
    static DEFAULT: OnceLock<String> = OnceLock::new();
    DEFAULT.get_or_init(|| {
        let explicit = std::env::var("FERROSCRIPT_INTL_LOCALE").ok();
        let posix = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter(|_| SYSTEM_LOCALE.load(std::sync::atomic::Ordering::Relaxed))
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
        explicit
            .or_else(|| posix.map(|value| value.split(['.', '@']).next().unwrap_or("").replace('_', "-")))
            .and_then(|tag| canonicalize(&tag))
            .filter(|tag| best_available(tag).as_deref() == Some(tag.as_str()))
            .unwrap_or_else(|| "en-US".into())
    })
}

/// Whether `tag` (canonical, without extensions) is available.
pub fn is_available(tag: &str) -> bool {
    available_index(tag).is_some()
}

/// Add likely subtags (Intl.Locale.prototype.maximize).
pub fn maximize(tag: &str) -> Option<String> {
    let mut locale = Locale::try_from_str(tag).ok()?;
    expander().maximize(&mut locale.id);
    Some(locale.to_string())
}

/// Remove likely subtags (Intl.Locale.prototype.minimize).
pub fn minimize(tag: &str) -> Option<String> {
    let mut locale = Locale::try_from_str(tag).ok()?;
    expander().minimize(&mut locale.id);
    Some(locale.to_string())
}

// ==== Time zones (the system's IANA database, through jiff) ====

/// The identifier of a named time zone with its case corrected, or `None`
/// if the host's database has no such zone. Links stay as they are
/// (`Asia/Calcutta`), and so do `Etc/UTC` and `GMT`.
pub fn time_zone(name: &str) -> Option<String> {
    if name.eq_ignore_ascii_case("UTC") {
        return Some("UTC".into());
    }
    let zone = jiff::tz::db().get(name).ok()?;
    let found = zone.iana_name()?;
    // The database may resolve a link to its target; keep the requested
    // identifier, with the database's case when it names it.
    if found.eq_ignore_ascii_case(name) {
        return Some(found.to_string());
    }
    jiff::tz::db()
        .available()
        .find(|available| available.as_str().eq_ignore_ascii_case(name))
        .map(|available| available.as_str().to_string())
}

/// The UTC offset in seconds of time zone `name` at `epoch_ms`.
pub fn time_zone_offset(name: &str, epoch_ms: f64) -> Option<i32> {
    let zone = if name == "UTC" { jiff::tz::TimeZone::UTC } else { jiff::tz::db().get(name).ok()? };
    let timestamp = jiff::Timestamp::from_millisecond(epoch_ms as i64).ok()?;
    Some(zone.to_offset(timestamp).seconds())
}

/// The primary identifiers of the host's named time zones, sorted.
pub fn time_zones() -> Vec<String> {
    let mut names: Vec<String> = jiff::tz::db().available().map(|name| name.as_str().to_string()).collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blob serves the payloads the engine starts with, with fallback.
    #[test]
    fn serves_with_fallback() {
        // DecimalSymbolsV1's id hash (FERROSCRIPT_INTL_TRACE shows it).
        let decimal = 0x8445_4331;
        assert!(serve(decimal, "en-US", false).is_ok());
        assert!(serve(decimal, "de-AT", false).is_ok());
        assert_eq!(serve(1, "en", false).err(), Some(UNKNOWN_MARKER));
        assert!(best_available("en-US").is_some());
        assert!(is_available("zh-TW"));
    }
}
