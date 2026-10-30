//! The host half of Intl (docs/intl.md).
//!
//! The engine linked into a program (crates/intl) carries no locale data.
//! It asks the host for one postcard payload per (marker, identifier)
//! through the `ferroscript:intl` imports, which src/intl.rs answers with
//! [`serve`]. Payloads come from ICU4X's compiled data linked here (all 2.3
//! data crates behind one `AllBaked` provider, markers.rs), with ICU4X's
//! locale fallback, and are serialized once and kept.
//!
//! The locale services are here too, because the host knows which locales
//! it has: [`canonicalize`] (CanonicalizeUnicodeLocaleId with alias data),
//! [`best_available`] (BestAvailableLocale) and [`default_locale`].

extern crate alloc;

use icu_locale::{LocaleCanonicalizer, LocaleExpander};
use icu_locale_core::{LanguageIdentifier, Locale};
use icu_provider::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

/// ICU4X's compiled data for every served marker.
pub struct AllBaked;

mod markers;
use markers::{icu, served_markers};

/// The 32-bit id of a marker, as the engine sends it.
pub const fn marker_hash(info: DataMarkerInfo) -> u32 {
    u32::from_le_bytes(info.id.hashed().to_bytes())
}

fn encode<M: DataMarker>(req: DataRequest) -> Result<Vec<u8>, DataError>
where
    AllBaked: DataProvider<M>,
    for<'a> <M::DataStruct as yoke::Yokeable<'a>>::Output: serde::Serialize,
{
    let response = AllBaked.load(req)?;
    postcard::to_allocvec(response.payload.get())
        .map_err(|_| DataError::custom("cannot serialize the payload"))
}

macro_rules! dispatch {
    ($($marker:path,)*) => {
        /// Serialize marker `marker`'s payload for `req`, or `None` for a
        /// marker this host does not serve.
        fn dispatch(marker: u32, req: DataRequest) -> Option<Result<Vec<u8>, DataError>> {
            $(
                if marker == const { marker_hash(<$marker as DataMarker>::INFO) } {
                    return Some(encode::<$marker>(req));
                }
            )*
            None
        }
    };
}
served_markers!(dispatch);

/// No such marker.
pub const UNKNOWN_MARKER: i32 = -1;
/// No locale in the identifier's fallback chain has data.
pub const NOT_FOUND: i32 = -2;

type Key = (u32, Box<str>, bool);

/// Encoded payloads by request, shared by every store in the process. The
/// set of identifiers is finite, but a program can ask for many of them, so
/// the cache is emptied when it grows past `CACHE_BYTES`.
struct Cache {
    payloads: HashMap<Key, Result<Arc<[u8]>, i32>>,
    bytes: usize,
}

const CACHE_BYTES: usize = 64 << 20;

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache { payloads: HashMap::new(), bytes: 0 }))
}

/// The payload for `marker` and identifier `id` (`locale`, then `\x1E` and
/// the marker attributes if any), after locale fallback. `prefix` allows a
/// prefix match of the attributes.
pub fn serve(marker: u32, id: &str, prefix: bool) -> Result<Arc<[u8]>, i32> {
    let key: Key = (marker, id.into(), prefix);
    if let Some(found) = cache().lock().unwrap().payloads.get(&key) {
        return found.clone();
    }
    let result = load(marker, id, prefix);
    let mut cache = cache().lock().unwrap();
    let size = result.as_ref().map_or(0, |bytes| bytes.len()) + id.len() + 32;
    if cache.bytes + size > CACHE_BYTES {
        cache.payloads.clear();
        cache.bytes = 0;
    }
    cache.bytes += size;
    cache.payloads.insert(key, result.clone());
    result
}

fn load(marker: u32, id: &str, prefix: bool) -> Result<Arc<[u8]>, i32> {
    let (locale, attributes) = id.split_once('\x1e').unwrap_or((id, ""));
    let locale: DataLocale = locale.parse().map_err(|_| NOT_FOUND)?;
    let attributes = DataMarkerAttributes::try_from_str(attributes).map_err(|_| NOT_FOUND)?;
    let mut metadata = DataRequestMetadata::default();
    metadata.attributes_prefix_match = prefix;
    metadata.silent = true;
    let req = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attributes, &locale),
        metadata,
    };
    match dispatch(marker, req) {
        None => Err(UNKNOWN_MARKER),
        Some(Ok(bytes)) => Ok(bytes.into()),
        Some(Err(_)) => Err(NOT_FOUND),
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
    if !tag.is_ascii() || !structurally_valid(tag) {
        return None;
    }
    let mut locale = Locale::try_from_str(tag).ok()?;
    canonicalizer().canonicalize(&mut locale);
    Some(locale.to_string())
}

/// The locales the host has data for: those of the markers markers.rs
/// iterates, and each with its likely region (`en` also as `en-US`), since
/// ICU4X's data omits a locale whose data equals its parent's.
fn available() -> &'static BTreeSet<String> {
    static AVAILABLE: OnceLock<BTreeSet<String>> = OnceLock::new();
    AVAILABLE.get_or_init(|| {
        fn add<M: DataMarker>(set: &mut BTreeSet<String>)
        where
            AllBaked: IterableDataProvider<M>,
        {
            if let Ok(ids) = AllBaked.iter_ids() {
                for id in ids {
                    let locale = id.locale.to_string();
                    if locale != "und" {
                        set.insert(locale);
                    }
                }
            }
        }
        let mut set = BTreeSet::new();
        add::<icu_decimal::provider::DecimalSymbolsV1>(&mut set);
        add::<icu_datetime::provider::names::DatetimeNamesMonthGregorianV1>(&mut set);
        add::<icu_datetime::provider::semantic_skeletons::DatetimePatternsGlueV1>(&mut set);
        add::<icu_plurals::provider::PluralsCardinalV1>(&mut set);
        add::<icu_list::provider::ListAndV1>(&mut set);
        add::<icu_collator::provider::CollationTailoringV1>(&mut set);
        let mut regional = Vec::new();
        for tag in &set {
            let Ok(id) = LanguageIdentifier::try_from_str(tag) else { continue };
            if id.region.is_some() || !id.variants.is_empty() {
                continue;
            }
            let mut max = id.clone();
            expander().maximize(&mut max);
            if let Some(region) = max.region {
                let mut with_region = id.clone();
                with_region.region = Some(region);
                regional.push(with_region.to_string());
            }
        }
        set.extend(regional);
        set
    })
}

/// BestAvailableLocale (ECMA-402 9.2.2) for a locale without extensions.
pub fn best_available(tag: &str) -> Option<String> {
    let available = available();
    let mut candidate = tag;
    loop {
        if available.contains(candidate) {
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
    available().contains(tag)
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
