//! Export the Intl payloads the host carries (docs/intl.md, "Host data").
//!
//! ICU4X's compiled data for every served marker (markers.rs) is iterated,
//! and the payloads of the chosen locales are serialized with postcard into
//! one blob, `$OUT_DIR/intl-data.bin`, that lib.rs serves from with ICU4X's
//! locale fallback. Identical payloads are stored once.
//!
//! The locales are the languages of a default set of common tags and of
//! the tags in `OFFSCRIPT_INTL_LOCALES` (comma-separated), each with all
//! its regional and script variants, plus every ancestor of those tags in
//! ICU4X's fallback chains; the root (`und`) and region-only identifiers
//! (`und-US`) are always kept. Nothing else in the environment matters, so
//! builds are reproducible; a system locale outside the set falls back at
//! run time (ECMA-402's lookup). The `all-locales` feature keeps every locale,
//! and `segmenter-dictionaries` adds the word segmentation dictionaries and
//! LSTM models.

extern crate alloc;

use icu_provider::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub struct AllBaked;

#[allow(dead_code, unused_imports)]
#[path = "markers.rs"]
mod markers;
use markers::{icu, served_markers, singleton_markers};

/// The default locale set: about 40 widely used UI languages with common
/// regional variants (the set docs/intl.md measured).
const DEFAULT_LOCALES: &str = "en,en-001,en-GB,en-AU,en-CA,en-IN,es,es-419,es-MX,fr,fr-CA,de,it,pt,pt-PT,nl,\
    sv,da,nb,fi,pl,cs,sk,hu,ro,ru,uk,bg,hr,sr,el,tr,he,ar,fa,hi,bn,th,vi,id,ms,ja,ko,zh,zh-Hant,zh-Hant-HK";

const fn marker_hash(info: DataMarkerInfo) -> u32 {
    u32::from_le_bytes(info.id.hashed().to_bytes())
}

#[derive(Default)]
struct Blob {
    /// marker hash -> (fallback priority, key -> payload index)
    markers: BTreeMap<u32, (u8, BTreeMap<String, u32>)>,
    payloads: Vec<(Vec<u8>, Option<u64>)>,
    index: HashMap<(Vec<u8>, Option<u64>), u32>,
}

impl Blob {
    /// Drop payloads no key refers to any more.
    fn compact(&mut self) {
        let mut used = vec![u32::MAX; self.payloads.len()];
        let mut payloads = Vec::new();
        for (_, keys) in self.markers.values_mut() {
            for index in keys.values_mut() {
                let old = *index as usize;
                if used[old] == u32::MAX {
                    used[old] = payloads.len() as u32;
                    payloads.push(std::mem::take(&mut self.payloads[old]));
                }
                *index = used[old];
            }
        }
        self.payloads = payloads;
        self.index.clear();
    }

    fn add(&mut self, marker: u32, priority: u8, key: String, bytes: Vec<u8>, checksum: Option<u64>) {
        let next = self.payloads.len() as u32;
        let index = *self.index.entry((bytes.clone(), checksum)).or_insert_with(|| {
            next
        });
        if index == next {
            self.payloads.push((bytes, checksum));
        }
        self.markers.entry(marker).or_insert_with(|| (priority, BTreeMap::new())).1.insert(key, index);
    }
}

fn priority(info: DataMarkerInfo) -> u8 {
    match info.fallback_config.priority {
        icu_provider::fallback::LocaleFallbackPriority::Script => 1,
        icu_provider::fallback::LocaleFallbackPriority::Region => 2,
        _ => 0,
    }
}

fn export<M: DataMarker>(blob: &mut Blob, keep: &dyn Fn(&str) -> bool)
where
    AllBaked: DataProvider<M> + IterableDataProvider<M>,
    for<'a> <M::DataStruct as yoke::Yokeable<'a>>::Output: serde::Serialize,
{
    let hash = marker_hash(M::INFO);
    let priority = priority(M::INFO);
    blob.markers.entry(hash).or_insert_with(|| (priority, BTreeMap::new()));
    let Ok(ids) = AllBaked.iter_ids() else { return };
    for id in ids {
        let locale = id.locale.to_string();
        if !keep(&locale) {
            continue;
        }
        let req = DataRequest { id: id.as_borrowed(), ..Default::default() };
        let Ok(response) = AllBaked.load(req) else { continue };
        let bytes = postcard::to_allocvec(response.payload.get()).expect("serialize an Intl payload");
        let attributes = id.marker_attributes.as_str();
        let key = if attributes.is_empty() { locale } else { format!("{locale}\x1e{attributes}") };
        blob.add(hash, priority, key, bytes, response.metadata.checksum);
    }
}

fn export_singleton<M: DataMarker>(blob: &mut Blob)
where
    AllBaked: DataProvider<M>,
    for<'a> <M::DataStruct as yoke::Yokeable<'a>>::Output: serde::Serialize,
{
    let Ok(response) = AllBaked.load(Default::default()) else { return };
    let bytes = postcard::to_allocvec(response.payload.get()).expect("serialize an Intl payload");
    blob.add(marker_hash(M::INFO), priority(M::INFO), "und".into(), bytes, response.metadata.checksum);
}

macro_rules! export_all {
    ($($marker:path,)*) => {
        fn export_all(blob: &mut Blob, keep: &dyn Fn(&str) -> bool) {
            $( export::<$marker>(blob, keep); )*
        }
    };
}
served_markers!(export_all);

macro_rules! export_singletons {
    ($($marker:path,)*) => {
        fn export_singletons(blob: &mut Blob) {
            $( export_singleton::<$marker>(blob); )*
        }
    };
}
singleton_markers!(export_singletons);

/// The locale tags to keep, with their fallback ancestors.
fn locales() -> BTreeSet<String> {
    let mut tags: Vec<String> = DEFAULT_LOCALES.split(',').map(str::to_string).collect();
    if let Ok(extra) = std::env::var("OFFSCRIPT_INTL_LOCALES") {
        tags.extend(extra.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_string));
    }
    let fallbacker = icu_locale_fallback::LocaleFallbacker::new();
    let mut keep = BTreeSet::new();
    for tag in tags {
        let Ok(locale) = tag.parse::<DataLocale>() else { continue };
        let mut chain = fallbacker.for_config(Default::default()).fallback_for(locale);
        loop {
            let current = chain.get();
            if current.is_unknown() {
                break;
            }
            keep.insert(current.to_string());
            chain.step();
        }
    }
    keep
}

fn write(blob: &Blob, available: &BTreeSet<String>, out: &mut Vec<u8>) {
    // Header and tables first, then the strings and payload bytes they
    // point into; offsets are absolute.
    let entries: usize = blob.markers.values().map(|(_, keys)| keys.len()).sum();
    let checksums: Vec<(u32, u64)> = blob
        .payloads
        .iter()
        .enumerate()
        .filter_map(|(index, (_, checksum))| checksum.map(|checksum| (index as u32, checksum)))
        .collect();
    let tables = 4 + 4 + blob.markers.len() * 16 + 4 + entries * 12 + 4 + blob.payloads.len() * 8
        + 4 + checksums.len() * 12 + 4 + available.len() * 8;
    let mut strings = Vec::new();
    let mut key_offsets = Vec::new();
    for (_, keys) in blob.markers.values() {
        for key in keys.keys() {
            key_offsets.push((tables + strings.len()) as u32);
            strings.extend_from_slice(key.as_bytes());
        }
    }
    let mut available_offsets = Vec::new();
    for tag in available {
        available_offsets.push((tables + strings.len()) as u32);
        strings.extend_from_slice(tag.as_bytes());
    }
    let payload_base = tables + strings.len();
    let push = |out: &mut Vec<u8>, value: u32| out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(b"FSI1");
    push(out, blob.markers.len() as u32);
    let mut first = 0u32;
    for (&hash, (priority, keys)) in &blob.markers {
        push(out, hash);
        push(out, u32::from(*priority));
        push(out, first);
        push(out, keys.len() as u32);
        first += keys.len() as u32;
    }
    push(out, entries as u32);
    let mut at = 0;
    for (_, keys) in blob.markers.values() {
        for (key, &payload) in keys {
            push(out, key_offsets[at]);
            push(out, key.len() as u32);
            push(out, payload);
            at += 1;
        }
    }
    push(out, blob.payloads.len() as u32);
    let mut offset = payload_base;
    for (bytes, _) in &blob.payloads {
        push(out, offset as u32);
        push(out, bytes.len() as u32);
        offset += bytes.len();
    }
    // The few payloads with a checksum, by payload index.
    push(out, checksums.len() as u32);
    for (index, checksum) in &checksums {
        push(out, *index);
        push(out, *checksum as u32);
        push(out, (*checksum >> 32) as u32);
    }
    push(out, available.len() as u32);
    for (tag, &offset) in available.iter().zip(&available_offsets) {
        push(out, offset);
        push(out, tag.len() as u32);
    }
    assert_eq!(out.len(), tables);
    out.extend_from_slice(&strings);
    for (bytes, _) in &blob.payloads {
        out.extend_from_slice(bytes);
    }
}

/// Expand the immutable supported-locale aliases once per build, using the
/// same baked likely-subtag data as the runtime's Intl.Locale operations.
fn expand_available(set: &mut BTreeSet<String>) {
    let expander = icu_locale::LocaleExpander::new_extended();
    let mut more = Vec::new();
    for tag in &*set {
        let Ok(id) = icu_locale_core::LanguageIdentifier::try_from_str(tag) else { continue };
        if !id.variants.is_empty() {
            continue;
        }
        let mut max = id.clone();
        expander.maximize(&mut max);
        let Some(region) = max.region else { continue };
        if id.region.is_none() {
            let mut with_region = id.clone();
            with_region.region = Some(region);
            more.push(with_region.to_string());
        }
        if let Some(script) = id.script {
            let mut regional = icu_locale_core::LanguageIdentifier::from((id.language, None, Some(region)));
            let alone = regional.clone();
            expander.maximize(&mut regional);
            if regional.script == Some(script) {
                more.push(alone.to_string());
            }
        }
    }
    set.extend(more);
}

// Unit categories partition by locale preferences, not by unit identity.
// Search every partition at a locale before following its fallback parent.
fn write_unit_marker_groups(out_dir: &std::path::Path) {
    use icu_experimental::dimension::provider::units::categorized_display_names::*;
    let mut source = String::from("fn unit_marker_group(hash: u32) -> Option<[u32; 3]> { match hash {\n");
    macro_rules! group {
        ($a:ty, $b:ty, $c:ty) => {{
            let hashes = [marker_hash(<$a>::INFO), marker_hash(<$b>::INFO), marker_hash(<$c>::INFO)];
            source.push_str(&format!("{} | {} | {} => Some({hashes:?}),\n", hashes[0], hashes[1], hashes[2]));
        }};
    }
    group!(UnitsNamesAreaCoreV1, UnitsNamesAreaExtendedV1, UnitsNamesAreaOutlierV1);
    group!(UnitsNamesDurationCoreV1, UnitsNamesDurationExtendedV1, UnitsNamesDurationOutlierV1);
    group!(UnitsNamesLengthCoreV1, UnitsNamesLengthExtendedV1, UnitsNamesLengthOutlierV1);
    group!(UnitsNamesMassCoreV1, UnitsNamesMassExtendedV1, UnitsNamesMassOutlierV1);
    group!(UnitsNamesVolumeCoreV1, UnitsNamesVolumeExtendedV1, UnitsNamesVolumeOutlierV1);
    source.push_str("_ => None, } }\n");
    source.push_str(&format!("const COLLATION_MARKER: u32 = {};\nconst DIGITS_MARKER: u32 = {};\n", marker_hash(icu::collator::provider::CollationTailoringV1::INFO), marker_hash(icu::decimal::provider::DecimalDigitsV1::INFO)));
    std::fs::write(out_dir.join("intl-unit-markers.rs"), source).unwrap();
}

// The supplement uses the same immutable blob ABI as ICU4X exports. Import
// only selected locale records; ordinary builds never access the network.
fn import_supplement(blob: &mut Blob, keep: &dyn Fn(&str) -> bool, data: &[u8]) {
    assert_eq!(&data[..4], b"FSI1");
    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    let markers = word(4);
    let entries = 8 + markers * 16 + 4;
    let payloads = entries + word(entries - 4) * 12 + 4;
    for i in 0..markers {
        let at = 8 + i * 16;
        let hash = word(at) as u32;
        assert!(!blob.markers.contains_key(&hash), "supplement marker collision");
        for j in word(at + 8)..word(at + 8) + word(at + 12) {
            let entry = entries + j * 12;
            let key = core::str::from_utf8(&data[word(entry)..word(entry) + word(entry + 4)]).unwrap();
            if !keep(key.split('\x1e').next().unwrap()) { continue; }
            let payload = payloads + word(entry + 8) * 8;
            let bytes = &data[word(payload)..word(payload) + word(payload + 4)];
            blob.add(hash, 0, key.to_owned(), bytes.to_vec(), None);
        }
    }
}

fn main() {
    // The blob depends on nothing else in the environment, so the binary is
    // the same whatever the build machine's locale.
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_INTL_LOCALES");
    println!("cargo:rerun-if-changed=markers.rs");
    println!("cargo:rerun-if-changed=data/number-supplement.bin");
    println!("cargo:rerun-if-changed=data/parts-supplement.bin");
    println!("cargo:rerun-if-changed=build.rs");
    let all = std::env::var_os("CARGO_FEATURE_ALL_LOCALES").is_some();
    let keep = locales();
    // Each kept language comes with all its regional and script variants
    // (ar-EG has its own digits, sr-Latn its script), which ICU4X's data
    // stores only where they differ from their parent.
    let languages: BTreeSet<String> = keep.iter().map(|tag| tag.split('-').next().unwrap_or("").to_string()).collect();
    let filter = |locale: &str| {
        all || locale == "und"
            || locale.starts_with("und-")
            || keep.contains(locale)
            || languages.contains(locale.split('-').next().unwrap_or(""))
    };
    let mut blob = Blob::default();
    export_all(&mut blob, &filter);
    export_singletons(&mut blob);
    import_supplement(&mut blob, &filter, include_bytes!("data/number-supplement.bin"));
    import_supplement(&mut blob, &filter, include_bytes!("data/parts-supplement.bin"));
    // Word segmentation dictionaries and LSTM models (4 MB, for Chinese,
    // Japanese and the Southeast Asian scripts) are not locale data; they
    // are carried only with the `segmenter-dictionaries` feature.
    if std::env::var_os("CARGO_FEATURE_SEGMENTER_DICTIONARIES").is_none() {
        for info in [
            icu::segmenter::provider::SegmenterDictionaryAutoV1::INFO,
            icu::segmenter::provider::SegmenterDictionaryExtendedV1::INFO,
            icu::segmenter::provider::SegmenterLstmAutoV1::INFO,
        ] {
            if let Some((_, keys)) = blob.markers.get_mut(&marker_hash(info)) {
                keys.clear();
            }
        }
        blob.compact();
    }

    // The available locales: those of the markers below that the blob has.
    let mut available = BTreeSet::new();
    for info in [
        icu::decimal::provider::DecimalSymbolsV1::INFO,
        icu::datetime::provider::names::DatetimeNamesMonthGregorianV1::INFO,
        icu::datetime::provider::semantic_skeletons::DatetimePatternsGlueV1::INFO,
        icu::plurals::provider::PluralsCardinalV1::INFO,
        icu::list::provider::ListAndV1::INFO,
        icu::collator::provider::CollationTailoringV1::INFO,
    ] {
        if let Some((_, keys)) = blob.markers.get(&marker_hash(info)) {
            for key in keys.keys() {
                let locale = key.split('\x1e').next().unwrap_or("");
                if locale != "und" && !locale.starts_with("und-") {
                    available.insert(locale.to_string());
                }
            }
        }
    }
    if !all {
        available.extend(keep.iter().cloned());
    }

    expand_available(&mut available);

    // Bytes per marker (each payload counted where it is first used), for
    // docs/intl.md.
    let mut seen = vec![false; blob.payloads.len()];
    let mut sizes: Vec<(usize, String)> = Vec::new();
    let mut names: HashMap<u32, &str> = HashMap::new();
    macro_rules! name_all { ($($marker:path,)*) => { $( names.insert(marker_hash(<$marker as DataMarker>::INFO), stringify!($marker)); )* }; }
    served_markers!(name_all);
    singleton_markers!(name_all);
    for (hash, (_, keys)) in &blob.markers {
        let mut bytes = 0;
        for &index in keys.values() {
            if !std::mem::replace(&mut seen[index as usize], true) {
                bytes += blob.payloads[index as usize].0.len();
            }
            bytes += 12;
        }
        sizes.push((bytes, names.get(hash).copied().unwrap_or("?").split_whitespace().collect()));
    }
    sizes.sort_by(|a, b| b.0.cmp(&a.0));
    let report: String = sizes.iter().map(|(bytes, name)| format!("{bytes}\t{name}\n")).collect();
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out_dir.join("intl-data-sizes.txt"), report).unwrap();

    // One bit per sorted available tag: only identities established by ICU
    // may bypass the general runtime parser/canonicalizer. No locale names
    // or alias output strings are duplicated.
    let canonicalizer = icu_locale::LocaleCanonicalizer::new_extended();
    let mut canonical = vec![0u8; available.len().div_ceil(8)];
    for (index, tag) in available.iter().enumerate() {
        if let Ok(mut locale) = icu_locale_core::Locale::try_from_str(tag) {
            canonicalizer.canonicalize(&mut locale);
            if locale.to_string() == *tag {
                canonical[index / 8] |= 1 << (index % 8);
            }
        }
    }
    std::fs::write(out_dir.join("intl-canonical.bin"), canonical).unwrap();

    write_unit_marker_groups(&out_dir);
    let mut out = Vec::new();
    write(&blob, &available, &mut out);
    std::fs::write(out_dir.join("intl-data.bin"), &out).unwrap();
    #[cfg(feature = "compressed-data")]
    {
        let compressed = zstd::bulk::compress(&out, 19).expect("compressing Intl data");
        std::fs::write(out_dir.join("intl-data.bin.zst"), compressed).unwrap();
    }
    println!(
        "cargo:warning=Intl data: {} bytes, {} payloads, {} locales{}",
        out.len(),
        blob.payloads.len(),
        available.len(),
        if all { " (all)" } else { "" }
    );
}
