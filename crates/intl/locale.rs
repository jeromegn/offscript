//! Locale operations: the host's locale services (host.rs) and the
//! numbering-system queries that need payloads.

use crate::host::{self, locale_op};
use crate::provider::HostProvider;
use crate::{Args, Error, Result, Value};
use alloc::string::String;
use icu_decimal::provider::{DecimalDigitsV1, DecimalSymbolsV1};
use icu_locale_core::Locale;
use icu_provider::buf::AsDeserializingBufferProvider;
use icu_provider::prelude::*;

pub(crate) const CANONICALIZE: u32 = 1;
pub(crate) const DEFAULT_LOCALE: u32 = 2;
pub(crate) const BEST_AVAILABLE: u32 = 3;
pub(crate) const NUMBERING_SYSTEM_SUPPORTED: u32 = 4;
pub(crate) const DEFAULT_NUMBERING_SYSTEM: u32 = 5;
pub(crate) const MAXIMIZE: u32 = 6;
pub(crate) const MINIMIZE: u32 = 7;
pub(crate) const TIME_ZONE: u32 = 8;
pub(crate) const TIME_ZONE_OFFSET: u32 = 9;

pub(crate) fn basic(op: u32, args: &Args) -> Result<Value> {
    match op {
        CANONICALIZE => locale_op(host::CANONICALIZE, &args.string(0))
            .map(Value::Text)
            .ok_or(Error::Range("Incorrect locale information provided")),
        DEFAULT_LOCALE => {
            Ok(locale_op(host::DEFAULT_LOCALE, "").map_or(Value::Undefined, Value::Text))
        }
        BEST_AVAILABLE => {
            Ok(locale_op(host::BEST_AVAILABLE, &args.string(0))
                .map_or(Value::Undefined, Value::Text))
        }
        MAXIMIZE => {
            Ok(locale_op(host::MAXIMIZE, &args.string(0)).map_or(Value::Undefined, Value::Text))
        }
        MINIMIZE => {
            Ok(locale_op(host::MINIMIZE, &args.string(0)).map_or(Value::Undefined, Value::Text))
        }
        TIME_ZONE => {
            Ok(locale_op(host::TIME_ZONE, &args.string(0)).map_or(Value::Undefined, Value::Text))
        }
        TIME_ZONE_OFFSET => {
            let mut input = args.string(0);
            input.push('\x1e');
            input.push_str(&args.string(1));
            Ok(locale_op(host::TIME_ZONE_OFFSET, &input).map_or(Value::Undefined, Value::Text))
        }
        NUMBERING_SYSTEM_SUPPORTED => Ok(Value::Boolean(digits_exist(&args.string(0)))),
        DEFAULT_NUMBERING_SYSTEM => default_numbering_system(&args.string(0)),
        21 => Ok(locale_op(12, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        17 => Ok(Value::Text(guest_tag(&args.string(0)))),
        _ => Err(Error::Type("unknown basic locale operation")),
    }
}

pub(crate) fn information(op: u32, args: &Args) -> Result<Value> {
    match op {
        12 => calendar_preferences(&args.string(0)).map(Value::Text),
        13 => Ok(locale_op(7, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        14 => Ok(locale_op(8, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        15 => Ok(locale_op(9, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        16 => week_info(&args.string(0)).map(Value::Text),
        18 => hour_cycle(&args.string(0)).map(Value::Text),
        _ => Err(Error::Type("unknown locale operation")),
    }
}

pub(crate) fn values(_op: u32, args: &Args) -> Result<Value> {
    supported_values(&args.string(0))
}

pub(crate) fn duration(_op: u32, args: &Args) -> Result<Value> {
    duration_info(&args.string(0)).map(Value::Text)
}

/// Whether the host has digits for numbering system `nu`: the numbering
/// systems Intl.NumberFormat supports.
fn digits_exist(nu: &str) -> bool {
    let Ok(attributes) = DataMarkerAttributes::try_from_str(nu) else {
        return false;
    };
    let provider = HostProvider.as_deserializing();
    DataProvider::<DecimalDigitsV1>::load(
        &provider,
        DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes(attributes),
            ..Default::default()
        },
    )
    .is_ok()
}

/// The locale's default numbering system (its number symbols' system).
fn default_numbering_system(tag: &str) -> Result<Value> {
    let locale = Locale::try_from_str(tag).map_err(|_| Error::Range("invalid locale"))?;
    let data_locale = DataLocale::from(&locale);
    let provider = HostProvider.as_deserializing();
    let response = DataProvider::<DecimalSymbolsV1>::load(
        &provider,
        DataRequest {
            id: DataIdentifierBorrowed::for_locale(&data_locale),
            ..Default::default()
        },
    )
    .map_err(|_| Error::Range("Intl data is missing for this locale"))?;
    Ok(Value::Text(String::from(response.payload.get().numsys())))
}

/// ICU4X's Language storage has a 3-byte bound; unknown 5–8-letter
/// Unicode language IDs retain their spelling in the host and use und data.
fn guest_tag(tag: &str) -> String {
    // Non-Unicode extensions do not participate in these data queries.
    // In particular a transformed language may be a valid unregistered
    // 5–8-letter ID that ICU4X's three-byte Language storage cannot parse.
    let mut result = String::new();
    let mut keep = true;
    for (i, subtag) in tag.split('-').enumerate() {
        if i > 0 && subtag.len() == 1 {
            if subtag == "x" {
                break;
            }
            keep = subtag == "u";
        }
        if keep {
            if !result.is_empty() {
                result.push('-');
            }
            result.push_str(if i == 0 && subtag.len() > 3 {
                "und"
            } else {
                subtag
            });
        }
    }
    result
}
fn subdivision_region(locale: &Locale, key: &str) -> Option<icu_locale_core::subtags::Region> {
    let value = locale
        .extensions
        .unicode
        .keywords
        .get(&key.parse().ok()?)?
        .to_string();
    let n = if value.as_bytes().first()?.is_ascii_digit() {
        3
    } else {
        2
    };
    if value.len() <= n || value.len() > 8 || !value.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let region = value
        .get(..n)?
        .parse::<icu_locale_core::subtags::Region>()
        .ok()?;
    let tag = locale_op(host::CANONICALIZE, &alloc::format!("und-{region}"))?;
    Locale::try_from_str(&tag).ok()?.id.region
}
fn regional_record(
    region: icu_locale_core::subtags::Region,
) -> Option<crate::number::data::Record> {
    let locale = DataLocale::try_from_str(&alloc::format!("und-{region}")).ok()?;
    crate::number::data::Record::load(0x46534e10, &locale, "")
}
fn preferred_region(tag: &str, locale: &Locale) -> icu_locale_core::subtags::Region {
    if let Some(region) = subdivision_region(locale, "rg").filter(|r| r.as_str() != "ZZ") {
        if regional_record(region).is_some_and(|r| r.get(0) == Some(region.as_str())) {
            return region;
        }
    }
    locale
        .id
        .region
        .or_else(|| subdivision_region(locale, "sd"))
        .or_else(|| {
            let maximal = locale_op(host::MAXIMIZE, tag)?;
            Locale::try_from_str(&guest_tag(&maximal)).ok()?.id.region
        })
        .unwrap_or_else(|| "001".parse().unwrap())
}
fn calendar_preferences(tag: &str) -> Result<String> {
    let locale =
        Locale::try_from_str(&guest_tag(tag)).map_err(|_| Error::Range("invalid locale"))?;
    regional_record(preferred_region(tag, &locale))
        .and_then(|r| r.get(1).map(String::from))
        .ok_or(Error::Range("missing calendar preferences"))
}
pub(crate) fn hour_cycle(tag: &str) -> Result<String> {
    let normalized = guest_tag(tag);
    let mut locale =
        Locale::try_from_str(&normalized).map_err(|_| Error::Range("invalid locale"))?;
    locale.id.region = Some(preferred_region(tag, &locale));
    locale.id.script = None;
    locale.id.variants = Default::default();
    locale.extensions = Default::default();
    let requested = locale.id.to_string();
    let first = crate::number::data::Record::load(0x46534e11, &DataLocale::from(&locale), "");
    if let Some(data) = first {
        if data.get(0) == Some(requested.as_str()) {
            return data
                .get(1)
                .map(String::from)
                .ok_or(Error::Range("missing hour-cycle preferences"));
        }
    }
    locale.id.language = icu_locale_core::subtags::Language::UNKNOWN;
    let data = crate::number::data::Record::load(0x46534e11, &DataLocale::from(&locale), "")
        .ok_or(Error::Range("missing hour-cycle preferences"))?;
    data.get(1)
        .map(String::from)
        .ok_or(Error::Range("missing hour-cycle preferences"))
}
fn week_info(tag: &str) -> Result<String> {
    let original = tag;
    let tag = guest_tag(tag);
    let mut locale = Locale::try_from_str(&tag).map_err(|_| Error::Range("invalid locale"))?;
    locale.id.region = Some(preferred_region(original, &locale));
    locale
        .extensions
        .unicode
        .keywords
        .remove(&"rg".parse().unwrap());
    locale
        .extensions
        .unicode
        .keywords
        .remove(&"sd".parse().unwrap());
    let week = icu_calendar::week::WeekInformation::try_new_unstable(
        &HostProvider.as_deserializing(),
        (&locale).into(),
    )
    .map_err(|_| Error::Range("missing week data"))?;
    let mut days = week
        .weekend()
        .map(|d| d as u8)
        .collect::<alloc::vec::Vec<_>>();
    days.sort_unstable();
    let mut result = alloc::format!("{};", week.first_weekday as u8);
    for (i, day) in days.into_iter().enumerate() {
        if i != 0 {
            result.push(',');
        }
        result.push(char::from(b'0' + day));
    }
    Ok(result)
}

fn supported_values(key: &str) -> Result<Value> {
    if key == "currency" {
        let record = crate::number::data::Record::load(0x46534e13, &DataLocale::default(), "")
            .ok_or(Error::Range("missing currency catalogue"))?;
        return Ok(record
            .get(0)
            .map_or(Value::Undefined, |s| Value::Text(s.into())));
    }
    Ok(locale_op(10, key).map_or(Value::Undefined, Value::Text))
}

fn duration_info(tag: &str) -> Result<String> {
    use icu_experimental::duration::provider::DigitalDurationDataV1;
    let locale = Locale::try_from_str(tag).map_err(|_| Error::Range("invalid locale"))?;
    let data = DataProvider::<DigitalDurationDataV1>::load(
        &HostProvider.as_deserializing(),
        DataRequest {
            id: DataIdentifierBorrowed::for_locale(&DataLocale::from(&locale)),
            ..Default::default()
        },
    )
    .map_err(|_| Error::Range("missing digital duration data"))?;
    Ok(alloc::format!(
        "{}\x1f{}",
        u8::from(data.payload.get().hms_padding.h > 1),
        data.payload.get().separator
    ))
}
