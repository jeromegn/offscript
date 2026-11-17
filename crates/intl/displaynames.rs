//! ECMA-402 DisplayNames: carried ICU4X name maps plus pinned CLDR glue.
use crate::number::data::Record;
use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result, Value};
use alloc::{string::String, vec::Vec};
use icu_experimental::dimension::provider::currency::displayname::CurrencyDisplaynameV1;
use icu_experimental::displaynames::{
    DisplayNamesOptions, Style,
    multi::{RegionDisplayNames, ScriptDisplayNames},
    provider::*,
};
use icu_locale_core::{DataLocale, LanguageIdentifier, Locale};
use icu_provider::{buf::AsDeserializingBufferProvider, prelude::*};
const DATA: Error = Error::Range("Intl display-name data is missing for this locale");
const CALENDARS: &[&str] = &[
    "buddhist",
    "chinese",
    "coptic",
    "core",
    "dangi",
    "ethiopic",
    "ethioaa",
    "gregory",
    "hebrew",
    "indian",
    "islamic",
    "islamic-civil",
    "islamic-rgsa",
    "islamic-tbla",
    "islamic-umalqura",
    "iso8601",
    "japanese",
    "persian",
    "roc",
];
const FIELDS: &[&str] = &[
    "era",
    "year",
    "quarter",
    "month",
    "weekOfYear",
    "weekday",
    "day",
    "dayPeriod",
    "hour",
    "minute",
    "second",
    "timeZoneName",
];
struct LanguageNames {
    languages: DataPayload<LanguageDisplayNamesV1>,
    locales: DataPayload<LocaleDisplayNamesV1>,
    scripts: DataPayload<ScriptDisplayNamesV1>,
    regions: DataPayload<RegionDisplayNamesV1>,
    variants: DataPayload<VariantDisplayNamesV1>,
    patterns: Record,
}
enum Names {
    Language(LanguageNames),
    Region(RegionDisplayNames, Option<Record>),
    Script(ScriptDisplayNames),
    Currency {
        locale: DataLocale,
        values: Vec<(String, Option<DataPayload<CurrencyDisplaynameV1>>)>,
    },
    Supplement(Record),
}
struct Entry {
    identity: i32,
    locale: Vec<u16>,
    options: [i32; 4],
    names: Names,
    resolved: Vec<(String, Option<String>)>,
}
static ENTRIES: Global<Vec<Entry>> = Global::new(Vec::new());
fn load<M: DataMarker>(
    locale: &DataLocale,
    attr: &str,
) -> core::result::Result<DataPayload<M>, DataError>
where
    for<'a> icu_provider::buf::DeserializingBufferProvider<'a, HostProvider>: DataProvider<M>,
{
    let attr = DataMarkerAttributes::try_from_str(attr)
        .map_err(|_| DataErrorKind::InvalidRequest.into_error())?;
    DataProvider::<M>::load(
        &HostProvider.as_deserializing(),
        DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attr, locale),
            ..Default::default()
        },
    )
    .map(|r| r.payload)
}
fn entry(args: &Args) -> Result<&'static mut Entry> {
    let options = [
        args.int(2, 0),
        args.int(3, 0),
        args.int(4, 0),
        args.int(5, 0),
    ];
    let identity = args.int(1, 0);
    let cache = ENTRIES.get();
    let locale = args.units(0);
    let index = match cache
        .iter()
        .position(|e| e.identity == identity && e.locale == locale && e.options == options)
    {
        Some(i) => i,
        None => {
            let tag = Locale::try_from_str(&args.string(0)).map_err(|_| DATA)?;
            let data = DataLocale::from(&tag);
            let provider = HostProvider.as_deserializing();
            let mut opts = DisplayNamesOptions::default();
            if options[1] != 0 {
                opts.style = Some(Style::Short);
            }
            let names = match options[0] {
                0 => Names::Language(LanguageNames {
                    languages: load(&data, "").map_err(|_| DATA)?,
                    locales: load(&data, "").map_err(|_| DATA)?,
                    scripts: load(&data, "").map_err(|_| DATA)?,
                    regions: load(&data, "").map_err(|_| DATA)?,
                    variants: load(&data, "").map_err(|_| DATA)?,
                    patterns: Record::load(0x46534e12, &data, "").ok_or(DATA)?,
                }),
                1 => Names::Region(
                    RegionDisplayNames::try_new_unstable(&provider, (&tag).into(), opts)
                        .map_err(|_| DATA)?,
                    (options[1] != 0)
                        .then(|| Record::load(0x46534e12, &data, ""))
                        .flatten(),
                ),
                2 => Names::Script(
                    ScriptDisplayNames::try_new_unstable(&provider, (&tag).into(), opts)
                        .map_err(|_| DATA)?,
                ),
                3 => Names::Currency {
                    locale: data,
                    values: Vec::new(),
                },
                _ => Names::Supplement(Record::load(0x46534e12, &data, "").ok_or(DATA)?),
            };
            if cache.len() == 32 {
                cache.remove(0);
            }
            cache.push(Entry {
                identity,
                locale: locale.to_vec(),
                options,
                names,
                resolved: Vec::new(),
            });
            cache.len() - 1
        }
    };
    Ok(&mut cache[index])
}
pub(crate) fn call(_op: u32, args: &Args) -> Result<Value> {
    let e = entry(args)?;
    let code = args.string(6);
    if let Some((_, result)) = e.resolved.iter().find(|(c, _)| c == &code) {
        return Ok(result.clone().map_or(Value::Undefined, Value::Text));
    }
    let style = e.options[1];
    let result = match &mut e.names {
        Names::Region(f, extra) => {
            if extra
                .as_ref()
                .and_then(|r| r.get(95))
                .is_some_and(|s| s.split(',').any(|v| v == code))
            {
                Some(code.clone())
            } else {
                code.parse().ok().and_then(|r| f.of(r)).map(String::from)
            }
        }
        Names::Script(f) => code.parse().ok().and_then(|r| f.of(r)).map(String::from),
        Names::Language(names) => language(
            names,
            &code,
            style != 0,
            e.options[2] != 0,
            e.options[3] != 0,
        ),
        Names::Currency { locale, values } => {
            let i = match values.iter().position(|(c, _)| c == &code) {
                Some(i) => i,
                None => {
                    if values.len() == 16 {
                        values.remove(0);
                    }
                    values.push((
                        code.clone(),
                        load::<CurrencyDisplaynameV1>(locale, &code).ok(),
                    ));
                    values.len() - 1
                }
            };
            values[i].1.as_ref().map(|v| String::from(&**v.get()))
        }
        Names::Supplement(data) => {
            let i = if e.options[0] == 4 {
                CALENDARS.iter().position(|s| *s == code).map(|i| 2 + i * 3)
            } else {
                FIELDS
                    .iter()
                    .position(|s| *s == code)
                    .map(|i| 2 + CALENDARS.len() * 3 + i * 3)
            };
            i.and_then(|i| data.get(i + style as usize))
                .map(String::from)
        }
    };
    if code.len() + result.as_ref().map_or(0, String::len) <= 1024 {
        if e.resolved.len() == 16 {
            e.resolved.remove(0);
        }
        e.resolved.push((code, result.clone()));
    }
    Ok(result.map_or(Value::Undefined, Value::Text))
}
/// Interpolate data tokens without interpreting braces within either value.
fn pattern(pattern: &str, a: &str, b: &str) -> String {
    let mut result = String::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('{') {
        result.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(tail) = rest.strip_prefix("{0}") {
            result.push_str(a);
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("{1}") {
            result.push_str(b);
            rest = tail;
        } else {
            result.push('{');
            rest = &rest[1..];
        }
    }
    result.push_str(rest);
    result
}
fn language(
    names: &LanguageNames,
    code: &str,
    short: bool,
    standard: bool,
    no_fallback: bool,
) -> Option<String> {
    let first = code.split('-').next()?;
    let long = (first.len() > 3).then_some(first);
    let normalized = long.map(|_| alloc::format!("und{}", &code[first.len()..]));
    let locale = Locale::try_from_str(normalized.as_deref().unwrap_or(code)).ok()?;
    let id = &locale.id;
    let lang = id.language.to_tinystr().to_unvalidated();
    let mut script = id.script;
    let mut region = id.region;
    let mut base = None;
    let mut remaining = id.variants.iter().copied().collect::<Vec<_>>();
    if !standard && long.is_none() && !remaining.is_empty() {
        let map = names.locales.get();
        let mut best = 0;
        for (key, value) in map.names.iter() {
            let Some(candidate) = core::str::from_utf8(key.as_bytes())
                .ok()
                .and_then(|s| LanguageIdentifier::try_from_str(s).ok())
            else {
                continue;
            };
            if candidate.language != id.language
                || candidate.script.is_some() && candidate.script != id.script
                || candidate.region.is_some() && candidate.region != id.region
                || !candidate
                    .variants
                    .iter()
                    .all(|v| id.variants.iter().any(|x| x == v))
            {
                continue;
            }
            let score = candidate.variants.iter().count()
                + usize::from(candidate.script.is_some())
                + usize::from(candidate.region.is_some());
            if score <= best {
                continue;
            }
            best = score;
            let value = if short {
                map.short_names.get(key).unwrap_or(value)
            } else {
                value
            };
            base = Some(String::from(value));
            script = if candidate.script.is_some() {
                None
            } else {
                id.script
            };
            region = if candidate.region.is_some() {
                None
            } else {
                id.region
            };
            remaining = id
                .variants
                .iter()
                .filter(|v| !candidate.variants.iter().any(|x| x == *v))
                .copied()
                .collect();
        }
    }
    if base.is_none() && !standard && long.is_none() {
        // Most-specific dialect wins; keep unused qualifiers for composition.
        for (s, r) in [(script, region), (script, None), (None, region)] {
            if s.is_none() && r.is_none() {
                continue;
            }
            let candidate = LanguageIdentifier::from((id.language, s, r));
            let map = names.locales.get();
            let name = if short {
                map.short_names
                    .get_by(|key| candidate.strict_cmp(key.as_bytes()).reverse())
            } else {
                None
            }
            .or_else(|| {
                map.names
                    .get_by(|key| candidate.strict_cmp(key.as_bytes()).reverse())
            });
            if let Some(name) = name {
                base = Some(String::from(name));
                if s.is_some() {
                    script = None;
                }
                if r.is_some() {
                    region = None;
                }
                break;
            }
        }
    }
    let fallback = |value: Option<&str>, code: String| -> Option<String> {
        value
            .map(String::from)
            .or_else(|| (!no_fallback).then_some(code))
    };
    let mut base = base.or_else(|| {
        if let Some(code) = long {
            return (!no_fallback).then(|| String::from(code));
        }
        let m = names.languages.get();
        fallback(
            if short {
                m.short_names.get(&lang)
            } else {
                None
            }
            .or_else(|| m.names.get(&lang)),
            id.language.to_string(),
        )
    })?;
    let mut qualifiers = Vec::new();
    if let Some(script) = script {
        let key = script.to_tinystr().to_unvalidated();
        let m = names.scripts.get();
        qualifiers.push(fallback(
            if short { m.short_names.get(&key) } else { None }.or_else(|| m.names.get(&key)),
            script.to_string(),
        )?);
    }
    if let Some(region) = region {
        let key = region.to_tinystr().to_unvalidated();
        let m = names.regions.get();
        let same = short
            && names
                .patterns
                .get(95)
                .is_some_and(|s| s.split(',').any(|s| s == region.as_str()));
        qualifiers.push(fallback(
            if same {
                Some(region.as_str())
            } else {
                if short { m.short_names.get(&key) } else { None }.or_else(|| m.names.get(&key))
            },
            region.to_string(),
        )?);
    }
    for variant in remaining.iter() {
        let key = variant.to_tinystr().to_unvalidated();
        let m = names.variants.get();
        qualifiers.push(fallback(m.names.get(&key), variant.to_string())?);
    }
    if !qualifiers.is_empty() {
        let glue = names.patterns.get(1)?;
        let mut joined = qualifiers.remove(0);
        for qualifier in qualifiers {
            joined = pattern(glue, &joined, &qualifier);
        }
        let template = names.patterns.get(0)?;
        if template.contains('(') {
            joined = joined.replace('(', "[").replace(')', "]");
        } else if template.contains('（') {
            joined = joined.replace('（', "［").replace('）', "］");
        }
        base = pattern(template, &base, &joined);
    }
    Some(base)
}
