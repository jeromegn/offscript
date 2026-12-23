//! The host half of Intl (docs/intl.md).
//!
//! The engine linked into a program (crates/intl) carries no locale data.
//! It asks the host for one postcard payload per (marker, identifier)
//! through the `offscript:intl` imports, which src/intl.rs answers with
//! [`serve`]. The payloads are in a blob that build.rs exports from ICU4X's
//! compiled data for a default set of locales (all of them with the
//! `all-locales` feature); `serve` finds one with ICU4X's locale fallback
//! and hands out a slice of the blob. With `compressed-data` the first use
//! decodes the blob once for all threads in the process.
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
#[cfg(not(feature = "compressed-data"))]
static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/intl-data.bin"));
static CANONICAL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/intl-canonical.bin"));

/// Return the raw immutable `FSI1` ICU4X payload blob (`intl-data.bin`) for
/// zero-copy read-only sharing (e.g. microVM Slot 0 mappings).
#[inline]
pub fn raw_data_blob() -> &'static [u8] {
    #[cfg(feature = "compressed-data")]
    return &tables().data;
    #[cfg(not(feature = "compressed-data"))]
    BLOB
}

include!(concat!(env!("OUT_DIR"), "/intl-unit-markers.rs"));

fn read_word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// The blob's tables: markers (16 bytes each), entries (12), payloads (8),
/// checksums (12) and available locales (8).
struct Tables {
    // The blob shares its indexes' OnceLock so the binary search loops
    // can read entries without checking initialization on each comparison.
    #[cfg(feature = "compressed-data")]
    data: Box<[u8]>,
    markers: usize,
    marker_count: usize,
    entries: usize,
    payloads: usize,
    checksums: usize,
    checksum_count: usize,
    available: usize,
    available_count: usize,
}

impl Tables {
    #[inline]
    fn bytes(&'static self) -> &'static [u8] {
        #[cfg(feature = "compressed-data")]
        return &self.data;
        #[cfg(not(feature = "compressed-data"))]
        BLOB
    }

    fn u32_at(&'static self, at: usize) -> u32 {
        read_word(self.bytes(), at)
    }

    fn slice_at(&'static self, at: usize) -> &'static [u8] {
        let offset = self.u32_at(at) as usize;
        &self.bytes()[offset..offset + self.u32_at(at + 4) as usize]
    }

    fn key(&'static self, entry: usize) -> &'static [u8] {
        self.slice_at(self.entries + entry * 12)
    }
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        #[cfg(feature = "compressed-data")]
        let data = {
            // Only the length of the original asset enters the binary.
            const SIZE: usize = include_bytes!(concat!(env!("OUT_DIR"), "/intl-data.bin")).len();
            let compressed = include_bytes!(concat!(env!("OUT_DIR"), "/intl-data.bin.zst"));
            let bytes = zstd::bulk::decompress(compressed, SIZE).expect("decoding embedded Intl data");
            assert_eq!(bytes.len(), SIZE, "wrong size for embedded Intl data");
            bytes.into_boxed_slice()
        };
        #[cfg(not(feature = "compressed-data"))]
        let data = BLOB;
        assert_eq!(&data[..4], b"FSI1", "unknown Intl data blob");
        let u32_at = |at| read_word(&data, at);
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
        Tables {
            #[cfg(feature = "compressed-data")]
            data,
            markers,
            marker_count,
            entries,
            payloads,
            checksums,
            checksum_count,
            available,
            available_count,
        }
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
        let found = t.u32_at(t.markers + mid * 16);
        if found == hash {
            let at = t.markers + mid * 16;
            return Some(Marker {
                priority: t.u32_at(at + 4),
                first: t.u32_at(at + 8) as usize,
                count: t.u32_at(at + 12) as usize,
            });
        }
        if found < hash {
            low = mid + 1
        } else {
            high = mid
        }
    }
    None
}

fn payload(entry: usize) -> Payload {
    let t = tables();
    let index = t.u32_at(t.entries + entry * 12 + 8);
    let at = t.payloads + index as usize * 8;
    let bytes = t.slice_at(at);
    let (mut low, mut high) = (0, t.checksum_count);
    let mut checksum = None;
    while low < high {
        let mid = (low + high) / 2;
        let at = t.checksums + mid * 12;
        let found = t.u32_at(at);
        if found == index {
            checksum = Some(u64::from(t.u32_at(at + 4)) | (u64::from(t.u32_at(at + 8)) << 32));
            break;
        }
        if found < index {
            low = mid + 1
        } else {
            high = mid
        }
    }
    Payload { bytes, checksum }
}

/// The entry for `wanted` in a marker's sorted keys; with `prefix`, the
/// first key that starts with it.
fn find(marker: &Marker, wanted: &[u8], prefix: bool) -> Option<usize> {
    let t = tables();
    let (mut low, mut high) = (marker.first, marker.first + marker.count);
    while low < high {
        let mid = (low + high) / 2;
        if t.key(mid) < wanted {
            low = mid + 1
        } else {
            high = mid
        }
    }
    if low < marker.first + marker.count {
        let found = t.key(low);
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
    if std::env::var_os("OFFSCRIPT_INTL_TRACE").is_some() {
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
            siblings
                .iter()
                .flatten()
                .find_map(|marker| find(marker, wanted, prefix))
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
    let mut chain = LocaleFallbacker::new()
        .for_config(config)
        .fallback_for(locale);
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

/// Parse the full Unicode language grammar while ICU4X stores registered
/// 2/3-letter languages. Unregistered 5–8-letter IDs have no alias entries.
#[derive(Default)]
struct LongLanguages {
    base: Option<String>,
    transform: Option<String>,
}
fn parse_locale(tag: &str) -> Option<(Locale, LongLanguages)> {
    let long = |s: &str| (5..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic());
    let first = tag.split('-').next()?;
    let base = long(first).then_some((0, first.len()));
    let mut transform = None;
    let mut offset = first.len() + 1;
    let mut subtags = tag.split('-').skip(1);
    while let Some(subtag) = subtags.next() {
        if subtag.eq_ignore_ascii_case("x") {
            break;
        }
        if subtag.eq_ignore_ascii_case("t") {
            if let Some(language) = subtags.next() {
                if long(language) {
                    transform = Some((offset + 2, offset + 2 + language.len()));
                }
            }
            break;
        }
        offset += subtag.len() + 1;
    }
    if base.is_none() && transform.is_none() {
        return Some((Locale::try_from_str(tag).ok()?, LongLanguages::default()));
    }
    let mut normalized = String::with_capacity(tag.len());
    let mut from = 0;
    let mut names = LongLanguages::default();
    for (index, range) in [base, transform].into_iter().enumerate() {
        if let Some((start, end)) = range {
            normalized.push_str(&tag[from..start]);
            normalized.push_str("und");
            let value = Some(tag[start..end].to_ascii_lowercase());
            if index == 0 {
                names.base = value;
            } else {
                names.transform = value;
            }
            from = end;
        }
    }
    normalized.push_str(&tag[from..]);
    Some((Locale::try_from_str(&normalized).ok()?, names))
}
fn restore_language(locale: Locale, names: LongLanguages) -> String {
    let mut tag = locale.to_string();
    if let Some(language) = names.base {
        tag = format!("{language}{}", &tag[tag.find('-').unwrap_or(tag.len())..]);
    }
    if let Some(language) = names.transform {
        // Other extensions' subtags are 2–8 characters, so the first `-t-` is
        // the transform singleton (private use sorts last). Replace tlang's
        // language subtag in place, whatever canonicalization left there.
        if let Some(at) = tag.find("-t-") {
            let start = at + 3;
            let end = tag[start..].find('-').map_or(tag.len(), |i| start + i);
            tag.replace_range(start..end, &language);
        }
    }
    tag
}

/// UTS #35 Annex C canonicalizes `tlang` as a full Unicode language
/// identifier; ICU4X 2.3 applies only its language rules there. Tags without
/// a transform language skip this entirely.
fn canonicalize_transform_language(locale: &mut Locale) {
    if let Some(lang) = locale.extensions.transform.lang.take() {
        let mut t = Locale::from(lang);
        canonicalizer().canonicalize(&mut t);
        locale.extensions.transform.lang = Some(t.id);
    }
}

/// ICU4X 2.3 explicitly omits the BCP47 type alias data (issue 746).
/// These generated, pinned rows stay in read-only storage; no decoded map is
/// retained. Ordinary tags without extension fields do not read the table.
fn canonicalize_extension_aliases(locale: &mut Locale) {
    use icu_locale_core::extensions::{transform, unicode};
    if locale.extensions.unicode.keywords.is_empty()
        && locale.extensions.transform.fields.is_empty()
    {
        return;
    }
    for row in include_str!("data/locale-aliases.txt").lines() {
        let mut fields = row.split(' ');
        let extension = fields.next().unwrap();
        let key = fields.next().unwrap();
        let alias = fields.next().unwrap();
        let preferred = fields.next().unwrap();
        if extension == "u" {
            let key = unicode::Key::try_from_str(key).unwrap();
            if locale
                .extensions
                .unicode
                .keywords
                .get(&key)
                .is_some_and(|value| value == &alias)
            {
                locale
                    .extensions
                    .unicode
                    .keywords
                    .set(key, unicode::Value::try_from_str(preferred).unwrap());
            }
        } else {
            let key = transform::Key::try_from_str(key).unwrap();
            if locale
                .extensions
                .transform
                .fields
                .get(&key)
                .is_some_and(|value| value == &transform::Value::try_from_str(alias).unwrap())
            {
                locale
                    .extensions
                    .transform
                    .fields
                    .set(key, transform::Value::try_from_str(preferred).unwrap());
            }
        }
    }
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
    let (mut locale, long) = parse_locale(tag)?;
    canonicalizer().canonicalize(&mut locale);
    canonicalize_transform_language(&mut locale);
    canonicalize_extension_aliases(&mut locale);
    Some(restore_language(locale, long))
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
        let found = t.slice_at(at);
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

/// The default locale: `OFFSCRIPT_INTL_LOCALE`, else, after
/// [`use_system_locale`], the POSIX locale (`LC_ALL`, `LC_MESSAGES`, `LANG`;
/// `en_US.UTF-8` is `en-US`), if it is available; otherwise `en-US`.
pub fn default_locale() -> &'static str {
    static DEFAULT: OnceLock<String> = OnceLock::new();
    DEFAULT.get_or_init(|| {
        let explicit = std::env::var("OFFSCRIPT_INTL_LOCALE").ok();
        let posix = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter(|_| SYSTEM_LOCALE.load(std::sync::atomic::Ordering::Relaxed))
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
        explicit
            .or_else(|| {
                posix.map(|value| {
                    value
                        .split(['.', '@'])
                        .next()
                        .unwrap_or("")
                        .replace('_', "-")
                })
            })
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
    let (mut locale, long) = parse_locale(tag)?;
    if long.base.is_none() {
        expander().maximize(&mut locale.id);
        // ICU4X intentionally leaves bare und unmodified; ECMA-402 applies
        // CLDR's final und fallback, carried in the same likely-subtags data.
        if locale.id.language.is_unknown()
            && locale.id.script.is_none()
            && locale.id.region.is_none()
        {
            let data =
                DataProvider::<icu_locale_fallback::provider::LocaleLikelySubtagsLanguageV1>::load(
                    &icu_locale_fallback::provider::Baked,
                    Default::default(),
                )
                .ok()?;
            let (language, script, region) = data.payload.get().und;
            locale.id.language = language;
            locale.id.script = Some(script);
            locale.id.region = Some(region);
        }
    }
    Some(restore_language(locale, long))
}

/// Remove likely subtags (Intl.Locale.prototype.minimize).
pub fn minimize(tag: &str) -> Option<String> {
    let (mut locale, long) = parse_locale(tag)?;
    if long.base.is_none() {
        locale = parse_locale(&maximize(tag)?)?.0;
        expander().minimize(&mut locale.id);
    }
    Some(restore_language(locale, long))
}

/// The carried collation identifiers, without decoding any tailoring.
pub fn collations(tag: &str) -> Option<String> {
    static TYPES: OnceLock<Vec<&'static str>> = OnceLock::new();
    let types = TYPES.get_or_init(|| {
        marker_attributes(COLLATION_MARKER)
            .into_iter()
            .filter(|s| !matches!(*s, "search" | "standard"))
            .collect()
    });
    let (locale, _) = parse_locale(tag)?;
    let base = locale.id.to_string();
    let found = best_available(&base).unwrap_or_else(|| default_locale().into());
    Some(
        types
            .iter()
            .filter(|co| serve(COLLATION_MARKER, &format!("{found}\x1e{co}"), false).is_ok())
            .copied()
            .collect::<Vec<_>>()
            .join(","),
    )
}
fn marker_attributes(hash: u32) -> Vec<&'static str> {
    let mut values = BTreeSet::new();
    if let Some(marker) = marker(hash) {
        let t = tables();
        for i in marker.first..marker.first + marker.count {
            if let Ok(key) = std::str::from_utf8(t.key(i)) {
                if let Some((_, attr)) = key.split_once('\x1e') {
                    if !attr.is_empty() {
                        values.insert(attr);
                    }
                }
            }
        }
    }
    values.into_iter().collect()
}
/// Script direction uses the same compiled metadata already carried by Intl.
pub fn text_direction(tag: &str) -> Option<String> {
    static DIRECTIONS: OnceLock<icu_locale::LocaleDirectionality> = OnceLock::new();
    let (mut locale, long) = parse_locale(tag)?;
    if long.base.is_some() && locale.id.script.is_none() {
        return None;
    }
    if long.base.is_none()
        && locale.id.language.is_unknown()
        && locale.id.script.is_none()
        && locale.id.region.is_none()
    {
        locale = parse_locale(&maximize(tag)?)?.0;
    }
    DIRECTIONS
        .get_or_init(icu_locale::LocaleDirectionality::new_extended)
        .get(&locale.id)
        .map(|d| {
            match d {
                icu_locale::Direction::LeftToRight => "ltr",
                icu_locale::Direction::RightToLeft => "rtl",
                _ => "ltr",
            }
            .into()
        })
}
/// Zone territories come from the host's IANA zone.tab, as do its offsets.
/// This immutable system catalogue is loaded only by the information query.
pub fn region_time_zones(tag: &str) -> Option<String> {
    let (locale, _) = parse_locale(tag)?;
    let region = locale.id.region?;
    Some(
        zone_regions()
            .get(region.as_str())
            .map_or_else(String::new, |v| v.join(",")),
    )
}
fn zone_regions() -> &'static std::collections::BTreeMap<String, Vec<String>> {
    static REGIONS: OnceLock<std::collections::BTreeMap<String, Vec<String>>> = OnceLock::new();
    REGIONS.get_or_init(|| {
        let mut result = std::collections::BTreeMap::<String, Vec<String>>::new();
        let mut paths = Vec::new();
        if let Ok(p) = std::env::var("TZDIR") {
            paths.push(std::path::PathBuf::from(p).join("zone.tab"));
        }
        paths.extend(
            [
                "/usr/share/zoneinfo/zone.tab",
                "/usr/share/lib/zoneinfo/zone.tab",
                "/etc/zoneinfo/zone.tab",
            ]
            .map(std::path::PathBuf::from),
        );
        let available = jiff::tz::db()
            .available()
            .map(|v| v.as_str().to_owned())
            .collect::<BTreeSet<_>>();
        for path in paths {
            if let Ok(text) = std::fs::read_to_string(path) {
                if text.len() > 1024 * 1024 {
                    continue;
                }
                for line in text.lines().filter(|l| !l.starts_with('#')) {
                    let mut fields = line.split('\t');
                    if let (Some(regions), Some(_), Some(zone)) =
                        (fields.next(), fields.next(), fields.next())
                    {
                        if !available.contains(zone) {
                            continue;
                        }
                        for region in regions.split(',') {
                            result.entry(region.into()).or_default().push(zone.into());
                        }
                    }
                }
                for zones in result.values_mut() {
                    zones.sort();
                    zones.dedup();
                }
                break;
            }
        }
        result
    })
}
/// zone.tab entries are primary even when zic links them across countries.
/// tzdata.zi additionally supplies non-location Zones (Etc/GMT offsets,
/// Factory). Reading Zone records avoids treating arbitrary aliases as primary.
fn primary_time_zones() -> String {
    let mut zones=zone_regions().values().flatten().cloned().collect::<BTreeSet<_>>();
    let available=jiff::tz::db().available().map(|v|v.as_str().to_owned()).collect::<BTreeSet<_>>();
    let mut paths=Vec::new();
    if let Ok(path)=std::env::var("TZDIR") {paths.push(std::path::PathBuf::from(path).join("tzdata.zi"));}
    paths.extend(["/usr/share/zoneinfo/tzdata.zi","/usr/share/lib/zoneinfo/tzdata.zi","/etc/zoneinfo/tzdata.zi"].map(std::path::PathBuf::from));
    for path in paths {
        if let Ok(text)=std::fs::read_to_string(path) {
            if text.len()>1024*1024 {continue;}
            for line in text.lines() {
                let mut fields=line.split_whitespace();
                if matches!(fields.next(),Some("Z"|"Zone")) {
                    if let Some(name)=fields.next() {
                        if !matches!(name,"Etc/UTC"|"Etc/GMT"|"GMT") && available.contains(name) {zones.insert(name.into());}
                    }
                }
            }
            break;
        }
    }
    zones.insert("UTC".into());
    zones.into_iter().collect::<Vec<_>>().join(",")
}

/// Catalogues enumerate immutable marker keys; no formatter is constructed.
pub fn supported_values(key: &str) -> Option<String> {
    match key {
        "numberingSystem" => Some(marker_attributes(DIGITS_MARKER).join(",")),
        "collation" => Some(
            marker_attributes(COLLATION_MARKER)
                .into_iter()
                .filter(|s| !matches!(*s, "standard" | "search"))
                .collect::<Vec<_>>()
                .join(","),
        ),
        "timeZone" => Some(primary_time_zones()),
        _ => None,
    }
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
    let zone = if name == "UTC" {
        jiff::tz::TimeZone::UTC
    } else {
        jiff::tz::db().get(name).ok()?
    };
    let timestamp = jiff::Timestamp::from_millisecond(epoch_ms as i64).ok()?;
    Some(zone.to_offset(timestamp).seconds())
}

/// The primary identifiers of the host's named time zones, sorted.
pub fn time_zones() -> Vec<String> {
    let mut names: Vec<String> = jiff::tz::db()
        .available()
        .map(|name| name.as_str().to_string())
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "compressed-data")]
    #[test]
    fn compact_blob_matches_export_and_is_shared() {
        let original = include_bytes!(concat!(env!("OUT_DIR"), "/intl-data.bin"));
        let other = std::thread::spawn(raw_data_blob);
        let data = raw_data_blob();
        assert!(data == original.as_slice());
        assert!(std::ptr::eq(data, other.join().unwrap()));
    }

    /// The blob serves the payloads the engine starts with, with fallback.
    #[test]
    fn serves_with_fallback() {
        // DecimalSymbolsV1's id hash (OFFSCRIPT_INTL_TRACE shows it).
        let decimal = 0x8445_4331;
        assert!(serve(decimal, "en-US", false).is_ok());
        assert!(serve(decimal, "de-AT", false).is_ok());
        assert_eq!(serve(1, "en", false).err(), Some(UNKNOWN_MARKER));
        assert!(best_available("en-US").is_some());
        assert!(is_available("zh-TW"));
    }

    /// tlang gets full Unicode language identifier canonicalization.
    #[test]
    fn canonicalizes_transform_language() {
        for (tag, expected) in [
            ("en-t-en-dd", "en-t-en-de"),
            ("en-t-en-qaai", "en-t-en-zinh"),
            ("en-t-ja-latn-hepburn-heploc", "en-t-ja-latn-alalc97"),
            ("en-t-en-arevela", "en-t-en"),
            ("en-t-aa-saaho", "en-t-ssy"),
            ("en-t-sgn-us", "en-t-ase"),
            ("en-t-und-su", "en-t-und-ru"),
            ("en-t-hy-su", "en-t-hy-am"),
            ("en-t-und-an", "en-t-und-cw"),
            ("en-t-iw", "en-t-he"),
            ("en-t-sh", "en-t-sr-latn"),
            ("en-t-en-dd-m0-names", "en-t-en-de-m0-prprname"),
            ("en-u-ca-gregory-t-en-dd", "en-t-en-de-u-ca-gregory"),
            ("en-t-abcde-SU", "en-t-abcde-ru"),
            ("en-t-abcde-hepburn-heploc", "en-t-abcde-alalc97"),
            ("en-t-abcde-arevela", "en-t-abcde"),
            ("en-t-abcde-x-t-und", "en-t-abcde-x-t-und"),
            ("abcde-t-abcdef-dd", "abcde-t-abcdef-de"),
        ] {
            let canonical = canonicalize(tag).unwrap();
            assert_eq!(canonical, expected, "{tag}");
            assert_eq!(canonicalize(&canonical).unwrap(), canonical, "{tag} idempotent");
        }
    }
}

/// Whether this host carries complex-script word dictionaries.
pub fn segmenter_dictionaries() -> bool {
    cfg!(feature = "segmenter-dictionaries")
}

// ==== Slot 0 locale index for Ring-0 guests ====

/// Magic of [`pack_slot0_locale_index`]'s output (`"FSIC"`, version 1).
pub const SLOT0_LOCALE_INDEX_MAGIC: [u8; 4] = *b"FSIC";

/// Precompute, for an `FSI1` payload blob, the locale services a Ring-0
/// guest otherwise asks the host for on every Intl constructor:
///
/// - one bit per available tag that is already canonical, so
///   `CanonicalizeUnicodeLocaleId` of those tags needs no host round trip
///   (the same identity bits as `intl-canonical.bin`, recomputed for `blob`);
/// - the ICU4X [`LocaleFallbacker`] chain of every available tag under each
///   fallback priority (language, script, region), so payload lookups that
///   miss the exact key resolve exactly as [`serve`] does;
/// - the unit marker groups [`serve`] searches together.
///
/// Layout (little-endian `u32`s): `"FSIC"`, version, available count, flags
/// (bit 0: [`segmenter_dictionaries`]), canonical bitset offset, chain table
/// offset (`available * 3` × `(offset, len)` of a `NUL`-separated chain in
/// the string pool, `len == u32::MAX` when the tag has no chain), group count,
/// group table offset (`count * 3` marker hashes), then the string pool.
/// Returns `None` for a blob that is not a well-formed `FSI1` export.
pub fn pack_slot0_locale_index(blob: &[u8]) -> Option<Vec<u8>> {
    let word = |at: usize| -> Option<usize> {
        Some(u32::from_le_bytes(blob.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    if blob.get(..4)? != b"FSI1" {
        return None;
    }
    let marker_count = word(4)?;
    let entries = 8 + marker_count * 16 + 4;
    let payloads = entries + word(entries - 4)? * 12 + 4;
    let checksums = payloads + word(payloads - 4)? * 8 + 4;
    let available = checksums + word(checksums - 4)? * 12 + 4;
    let available_count = word(available - 4)?;
    let mut tags = Vec::with_capacity(available_count);
    for i in 0..available_count {
        let (offset, len) = (word(available + i * 8)?, word(available + i * 8 + 4)?);
        tags.push(std::str::from_utf8(blob.get(offset..offset + len)?).ok()?);
    }

    let mut groups: Vec<[u32; 3]> = Vec::new();
    for i in 0..marker_count {
        if let Some(group) = unit_marker_group(word(8 + i * 16)? as u32) {
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
    }

    let mut canonical = vec![0u8; available_count.div_ceil(8)];
    let mut pool: Vec<u8> = Vec::new();
    let mut pooled: std::collections::HashMap<Vec<u8>, (u32, u32)> = Default::default();
    let mut chains = Vec::with_capacity(available_count * 3);
    let fallbacker = LocaleFallbacker::new();
    for (index, tag) in tags.iter().enumerate() {
        if let Ok(mut locale) = Locale::try_from_str(tag) {
            canonicalizer().canonicalize(&mut locale);
            if locale.to_string() == *tag {
                canonical[index / 8] |= 1 << (index % 8);
            }
        }
        for priority in [
            LocaleFallbackPriority::Language,
            LocaleFallbackPriority::Script,
            LocaleFallbackPriority::Region,
        ] {
            let Ok(locale) = tag.parse::<DataLocale>() else {
                chains.push((0, u32::MAX));
                continue;
            };
            let mut config = LocaleFallbackConfig::default();
            config.priority = priority;
            let mut chain = fallbacker.for_config(config).fallback_for(locale);
            let mut text = Vec::new();
            loop {
                if !text.is_empty() {
                    text.push(0);
                }
                text.extend_from_slice(chain.get().to_string().as_bytes());
                if chain.get().is_unknown() {
                    break;
                }
                chain.step();
            }
            let at = *pooled.entry(text).or_insert_with_key(|text| {
                let at = (pool.len() as u32, text.len() as u32);
                pool.extend_from_slice(text);
                at
            });
            chains.push(at);
        }
    }

    const HEADER: usize = 32;
    let canonical_off = HEADER;
    let chains_off = (canonical_off + canonical.len()).next_multiple_of(4);
    let groups_off = chains_off + chains.len() * 8;
    let pool_off = groups_off + groups.len() * 12;
    let mut out = Vec::with_capacity(pool_off + pool.len());
    out.extend_from_slice(&SLOT0_LOCALE_INDEX_MAGIC);
    for value in [
        1,
        available_count as u32,
        u32::from(segmenter_dictionaries()),
        canonical_off as u32,
        chains_off as u32,
        groups.len() as u32,
        groups_off as u32,
    ] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&canonical);
    out.resize(chains_off, 0);
    for (offset, len) in chains {
        let offset = if len == u32::MAX {
            0
        } else {
            offset + pool_off as u32
        };
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
    }
    for group in &groups {
        for hash in group {
            out.extend_from_slice(&hash.to_le_bytes());
        }
    }
    out.extend_from_slice(&pool);
    Some(out)
}
