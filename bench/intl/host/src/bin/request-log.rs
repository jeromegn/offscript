//! Which ICU4X payloads does each Intl operation load? (docs/intl.md)
//!
//! `request-log KEYS.json` constructs formatters for several components and
//! locales through a provider that logs every request and answers from
//! ICU4X's compiled data (all 2.3 components behind one `AllBaked`, with
//! locale fallback as the host would do it). Each request is printed with the
//! identifier that answered it and that value's bytes, looked up in the
//! per-identifier sizes `subset-data --keys` writes (bench/intl/measure.py
//! --reports-only). Those are the payloads a host would send a guest.

extern crate alloc;

use icu_calendar::{AnyCalendar, AnyCalendarKind, Gregorian};
use icu_datetime::fieldsets::YMD;
use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder, ZoneStyle};
use icu_datetime::options::{Length, TimePrecision};
use icu_datetime::{DateTimeFormatter, DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter};
use icu_decimal::{DecimalFormatter, DecimalFormatterPreferences};
use icu_locale_core::Locale;
use icu_plurals::{PluralRules, PluralRulesPreferences};
use icu_provider::prelude::*;
use icu_time::zone::IanaParser;
use std::cell::RefCell;

pub struct AllBaked;

#[allow(unused_imports)]
const _: () = {
    pub mod icu {
        pub use icu_calendar as calendar;
        pub use icu_datetime as datetime;
        pub use icu_decimal as decimal;
        pub use icu_plurals as plurals;
        pub use icu_time as time;
    }
    icu_decimal_data::make_provider!(AllBaked);
    icu_decimal_data::impl_decimal_compact_long_v1!(AllBaked);
    icu_decimal_data::impl_decimal_compact_short_v1!(AllBaked);
    icu_decimal_data::impl_decimal_digits_v1!(AllBaked);
    icu_decimal_data::impl_decimal_symbols_v1!(AllBaked);
    icu_plurals_data::impl_plurals_cardinal_v1!(AllBaked);
    icu_plurals_data::impl_plurals_ordinal_v1!(AllBaked);
    icu_plurals_data::impl_plurals_ranges_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_dayperiod_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_buddhist_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_chinese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_coptic_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_dangi_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_ethiopian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_gregorian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_hebrew_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_hijri_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_indian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_japanese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_persian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_month_roc_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_weekday_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_buddhist_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_chinese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_coptic_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_dangi_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_ethiopian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_gregorian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_hebrew_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_hijri_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_indian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_japanese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_persian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_names_year_roc_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_buddhist_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_chinese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_coptic_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_dangi_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_ethiopian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_gregorian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_hebrew_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_hijri_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_indian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_japanese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_persian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_date_roc_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_glue_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_buddhist_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_chinese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_coptic_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_dangi_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_ethiopian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_gregorian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_hebrew_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_hijri_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_indian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_japanese_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_persian_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_date_roc_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_glue_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_range_time_v1!(AllBaked);
    icu_datetime_data::impl_datetime_patterns_time_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_cities_override_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_cities_root_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_essentials_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_generic_long_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_generic_short_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_locations_override_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_locations_root_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_specific_long_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_specific_short_v1!(AllBaked);
    icu_datetime_data::impl_timezone_names_standard_long_v1!(AllBaked);
    icu_calendar_data::impl_calendar_japanese_modern_v1!(AllBaked);
    icu_calendar_data::impl_calendar_preferred_v1!(AllBaked);
    icu_calendar_data::impl_calendar_week_v1!(AllBaked);
    icu_time_data::impl_timezone_identifiers_iana_core_v1!(AllBaked);
    icu_time_data::impl_timezone_identifiers_iana_extended_v1!(AllBaked);
    icu_time_data::impl_timezone_identifiers_windows_v1!(AllBaked);
    icu_time_data::impl_timezone_periods_v1!(AllBaked);
};

struct Request {
    marker: &'static str,
    locale: String,
    attributes: String,
    prefix: bool,
    resolved: Option<String>,
    ok: bool,
}

#[derive(Default)]
struct Log(RefCell<Vec<Request>>);

impl<M: DataMarker> DataProvider<M> for Log
where
    AllBaked: DataProvider<M>,
{
    fn load(&self, req: DataRequest) -> Result<DataResponse<M>, DataError> {
        let result = AllBaked.load(req);
        self.0.borrow_mut().push(Request {
            // DataMarkerId::name needs the `export` feature; the type name has it.
            marker: std::any::type_name::<M>().rsplit("::").next().unwrap(),
            locale: req.id.locale.to_string(),
            attributes: req.id.marker_attributes.as_str().to_string(),
            prefix: req.metadata.attributes_prefix_match,
            resolved: result.as_ref().ok().and_then(|r| r.metadata.locale.as_ref()).map(|l| l.to_string()),
            ok: result.is_ok(),
        });
        result
    }
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn bytes(keys: &serde_json::Value, request: &Request) -> Option<(String, u64)> {
    let marker = keys.get(snake(request.marker))?.as_object()?;
    let locale = request.resolved.clone().unwrap_or_else(|| request.locale.clone());
    let key = if request.attributes.is_empty() { locale.clone() } else { format!("{locale}/{}", request.attributes) };
    if let Some(n) = marker.get(&key).and_then(|v| v.as_u64()) {
        return Some((key, n));
    }
    if request.prefix {
        return marker
            .iter()
            .find(|(k, _)| k.starts_with(&key))
            .and_then(|(k, v)| Some((k.clone(), v.as_u64()?)));
    }
    None
}

type Scenario = fn(&Log, &Locale) -> bool;

fn main() {
    let keys_path = std::env::args().nth(1).expect("usage: request-log KEYS.json");
    let keys: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(keys_path).unwrap()).unwrap();
    let scenarios: &[(&str, Scenario)] = &[
        ("NumberFormat (DecimalFormatter)", |log, l| {
            DecimalFormatter::try_new_unstable(log, DecimalFormatterPreferences::from(l), Default::default()).is_ok()
        }),
        ("PluralRules cardinal", |log, l| {
            PluralRules::try_new_cardinal_unstable(log, PluralRulesPreferences::from(l)).is_ok()
        }),
        ("PluralRules ordinal", |log, l| {
            PluralRules::try_new_ordinal_unstable(log, PluralRulesPreferences::from(l)).is_ok()
        }),
        ("DateTimeFormat Gregorian YMD medium, fixed field set", |log, l| {
            FixedCalendarDateTimeFormatter::<Gregorian, YMD>::try_new_unstable(
                log,
                DateTimeFormatterPreferences::from(l),
                YMD::medium(),
            )
            .is_ok()
        }),
        ("DateTimeFormat YMD + hour:minute medium (dateStyle/timeStyle medium)", |log, l| {
            let mut b = FieldSetBuilder::new();
            b.length = Some(Length::Medium);
            b.date_fields = Some(DateFields::YMD);
            b.time_precision = Some(TimePrecision::Minute);
            let fs = b.build_composite_datetime().unwrap();
            DateTimeFormatter::try_new_unstable(log, DateTimeFormatterPreferences::from(l), fs).is_ok()
        }),
        ("DateTimeFormat weekday + YMD long (dateStyle full)", |log, l| {
            let mut b = FieldSetBuilder::new();
            b.length = Some(Length::Long);
            b.date_fields = Some(DateFields::YMDE);
            let fs = b.build_composite_datetime().unwrap();
            DateTimeFormatter::try_new_unstable(log, DateTimeFormatterPreferences::from(l), fs).is_ok()
        }),
        ("DateTimeFormat YMD + minute + timeZoneName long", |log, l| {
            let mut b = FieldSetBuilder::new();
            b.length = Some(Length::Medium);
            b.date_fields = Some(DateFields::YMD);
            b.time_precision = Some(TimePrecision::Minute);
            b.zone_style = Some(ZoneStyle::SpecificLong);
            let fs = b.build_composite().unwrap();
            DateTimeFormatter::try_new_unstable(log, DateTimeFormatterPreferences::from(l), fs).is_ok()
        }),
        ("DateTimeFormat YMD + minute + timeZoneName short", |log, l| {
            let mut b = FieldSetBuilder::new();
            b.length = Some(Length::Medium);
            b.date_fields = Some(DateFields::YMD);
            b.time_precision = Some(TimePrecision::Minute);
            b.zone_style = Some(ZoneStyle::SpecificShort);
            let fs = b.build_composite().unwrap();
            DateTimeFormatter::try_new_unstable(log, DateTimeFormatterPreferences::from(l), fs).is_ok()
        }),
    ];
    let locales = ["en-US", "ja-JP", "pl-PL", "ar-EG", "ru-RU", "de-DE", "th-TH", "ja-JP-u-ca-japanese", "ar-SA"];
    let mut out = serde_json::Map::new();
    for (name, scenario) in scenarios {
        let mut per_locale = serde_json::Map::new();
        for tag in locales {
            let locale: Locale = tag.parse().unwrap();
            let log = Log::default();
            let ok = scenario(&log, &locale);
            let mut total = 0;
            let requests: Vec<_> = log
                .0
                .borrow()
                .iter()
                .map(|r| {
                    let found = if r.ok { bytes(&keys, r) } else { None };
                    total += found.as_ref().map_or(0, |f| f.1);
                    serde_json::json!({
                        "marker": r.marker,
                        "request": if r.attributes.is_empty() { r.locale.clone() } else { format!("{}/{}", r.locale, r.attributes) },
                        "answered_by": found.as_ref().map(|f| f.0.clone()),
                        "bytes": found.map(|f| f.1),
                        "ok": r.ok,
                    })
                })
                .collect();
            per_locale.insert(
                tag.into(),
                serde_json::json!({"ok": ok, "requests": requests.len(), "bytes": total, "log": requests}),
            );
        }
        out.insert(name.to_string(), per_locale.into());
    }
    // Locale-independent data: calendars and the IANA parser.
    let mut other = serde_json::Map::new();
    for (name, kind) in [
        ("Japanese", AnyCalendarKind::Japanese),
        ("Chinese", AnyCalendarKind::Chinese),
        ("Hebrew", AnyCalendarKind::Hebrew),
        ("HijriUmmAlQura", AnyCalendarKind::HijriUmmAlQura),
    ] {
        let log = Log::default();
        let ok = AnyCalendar::try_new_unstable(&log, kind).is_ok();
        let requests: Vec<_> = log.0.borrow().iter().map(|r| serde_json::json!([r.marker, bytes(&keys, r).map(|f| f.1)])).collect();
        other.insert(format!("AnyCalendar {name}"), serde_json::json!({"ok": ok, "log": requests}));
    }
    let log = Log::default();
    let ok = IanaParser::try_new_unstable(&log).is_ok();
    let requests: Vec<_> = log.0.borrow().iter().map(|r| serde_json::json!([r.marker, bytes(&keys, r).map(|f| f.1)])).collect();
    other.insert("IanaParser".into(), serde_json::json!({"ok": ok, "log": requests}));
    out.insert("locale-independent".into(), other.into());
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
