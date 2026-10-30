//! Intl.DateTimeFormat over ICU4X's semantic skeletons.
//!
//! The JavaScript layer resolves ECMA-402's component options into one
//! ICU4X composite field set (date fields, one length, time precision,
//! time zone style, year style) and the hour cycle; the engine formats an
//! instant at a UTC offset that the host's time zone database gave.
//!
//! | index | operand |
//! | --- | --- |
//! | 0 | locale, with `-u-ca-` and `-u-nu-` when resolved |
//! | 1 | date fields: 0 none, 1 D, 2 MD, 3 YMD, 4 DE, 5 MDE, 6 YMDE, 7 E, 8 M, 9 YM, 10 Y |
//! | 2 | length: 0 long, 1 medium, 2 short |
//! | 3 | time precision: -1 none, 0 hour, 1 minute, 2 second, 3-5 one to three fraction digits |
//! | 4 | zone style: -1 none, then ICU4X's `ZoneStyle` in order |
//! | 5 | year style: 0 auto, 1 full, 2 with era |
//! | 6 | hour cycle: -1 the locale's, 0 h11, 1 h12, 2 h23, 3 the locale's 12-hour, 4 its 24-hour |
//! | 7 | epoch milliseconds |
//! | 8 | UTC offset in seconds at that instant |
//! | 9 | IANA time zone id, or undefined for an offset time zone |

use crate::parts::{Collector, collect};
use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result, Value};
use alloc::string::String;
use alloc::vec::Vec;
use icu_calendar::{AnyCalendarKind, Date, Iso};
use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder, ZoneStyle};
use icu_datetime::fieldsets::enums::CompositeFieldSet;
use icu_datetime::options::{Length, SubsecondDigits, TimePrecision, YearStyle};
use icu_datetime::{DateTimeFormatter, DateTimeFormatterPreferences};
use icu_locale_core::Locale;
use icu_locale_core::preferences::extensions::unicode::keywords::HourCycle;
use icu_provider::buf::AsDeserializingBufferProvider;
use icu_time::zone::{IanaParser, TimeZone, UtcOffset, ZoneNameTimestamp};
use icu_time::{Time, ZonedDateTime};

pub(crate) const DTF_FORMAT: u32 = 200;
pub(crate) const DTF_FORMAT_PARTS: u32 = 201;
pub(crate) const DTF_DEFAULT_CALENDAR: u32 = 202;
pub(crate) const DTF_HOUR_CYCLE: u32 = 203;
pub(crate) const DTF_RESOLVED_CALENDAR: u32 = 204;

pub(crate) fn call(op: u32, args: &Args) -> Result<Value> {
    match op {
        DTF_FORMAT => format(args, false).map(Value::Text),
        DTF_FORMAT_PARTS => format(args, true).map(Value::Text),
        DTF_DEFAULT_CALENDAR => default_calendar(args).map(Value::Text),
        DTF_HOUR_CYCLE => hour_cycle(args).map(Value::Text),
        DTF_RESOLVED_CALENDAR => resolved_calendar(args).map(Value::Text),
        _ => Err(Error::Type("unknown DateTimeFormat operation")),
    }
}

const DATA: Error = Error::Range("Intl data is missing for this locale");

fn locale(args: &Args) -> Result<Locale> {
    Locale::try_from_str(&args.string(0)).map_err(|_| Error::Range("invalid locale"))
}

/// The BCP 47 identifier of a calendar.
pub(crate) fn calendar_id(kind: AnyCalendarKind) -> &'static str {
    match kind {
        AnyCalendarKind::Buddhist => "buddhist",
        AnyCalendarKind::Chinese => "chinese",
        AnyCalendarKind::Coptic => "coptic",
        AnyCalendarKind::Dangi => "dangi",
        AnyCalendarKind::Ethiopian => "ethiopic",
        AnyCalendarKind::EthiopianAmeteAlem => "ethioaa",
        AnyCalendarKind::Hebrew => "hebrew",
        AnyCalendarKind::Indian => "indian",
        AnyCalendarKind::HijriTabularTypeIIFriday => "islamic-civil",
        AnyCalendarKind::HijriTabularTypeIIThursday => "islamic-tbla",
        AnyCalendarKind::HijriUmmAlQura => "islamic-umalqura",
        AnyCalendarKind::Iso => "iso8601",
        AnyCalendarKind::Japanese => "japanese",
        AnyCalendarKind::Persian => "persian",
        AnyCalendarKind::Roc => "roc",
        _ => "gregory",
    }
}

fn prefs(args: &Args, locale: &Locale) -> DateTimeFormatterPreferences {
    let mut prefs = DateTimeFormatterPreferences::from(locale);
    prefs.hour_cycle = match args.int(6, -1) {
        0 => Some(HourCycle::H11),
        1 => Some(HourCycle::H12),
        2 => Some(HourCycle::H23),
        3 => Some(HourCycle::Clock12),
        4 => Some(HourCycle::Clock24),
        _ => prefs.hour_cycle,
    };
    prefs
}

fn field_set(args: &Args) -> Result<CompositeFieldSet> {
    let mut builder = FieldSetBuilder::new();
    builder.length = Some(match args.int(2, 2) {
        0 => Length::Long,
        1 => Length::Medium,
        _ => Length::Short,
    });
    builder.date_fields = match args.int(1, 0) {
        1 => Some(DateFields::D),
        2 => Some(DateFields::MD),
        3 => Some(DateFields::YMD),
        4 => Some(DateFields::DE),
        5 => Some(DateFields::MDE),
        6 => Some(DateFields::YMDE),
        7 => Some(DateFields::E),
        8 => Some(DateFields::M),
        9 => Some(DateFields::YM),
        10 => Some(DateFields::Y),
        _ => None,
    };
    builder.time_precision = match args.int(3, -1) {
        0 => Some(TimePrecision::Hour),
        1 => Some(TimePrecision::Minute),
        2 => Some(TimePrecision::Second),
        3 => Some(TimePrecision::Subsecond(SubsecondDigits::S1)),
        4 => Some(TimePrecision::Subsecond(SubsecondDigits::S2)),
        5 => Some(TimePrecision::Subsecond(SubsecondDigits::S3)),
        _ => None,
    };
    builder.zone_style = match args.int(4, -1) {
        0 => Some(ZoneStyle::SpecificLong),
        1 => Some(ZoneStyle::SpecificShort),
        2 => Some(ZoneStyle::LocalizedOffsetLong),
        3 => Some(ZoneStyle::LocalizedOffsetShort),
        4 => Some(ZoneStyle::GenericLong),
        5 => Some(ZoneStyle::GenericShort),
        6 => Some(ZoneStyle::Location),
        7 => Some(ZoneStyle::ExemplarCity),
        _ => None,
    };
    if matches!(builder.date_fields, Some(DateFields::YMD | DateFields::YMDE | DateFields::YM | DateFields::Y)) {
        builder.year_style = match args.int(5, 0) {
            1 => Some(YearStyle::Full),
            2 => Some(YearStyle::WithEra),
            _ => None,
        };
    }
    // ICU4X has no field set for some combinations (a year and month with a
    // time, a time zone with a date alone): add the fewest fields that make
    // one.
    let mut attempt = builder.clone();
    for step in 0..3 {
        if let Ok(field_set) = attempt.clone().build_composite() {
            return Ok(field_set);
        }
        match step {
            0 => {
                attempt.date_fields = match attempt.date_fields {
                    Some(DateFields::Y | DateFields::YM) => Some(DateFields::YMD),
                    Some(DateFields::M) => Some(DateFields::MD),
                    other => other,
                };
                if attempt.date_fields != Some(DateFields::YMD) {
                    attempt.year_style = None;
                }
            }
            1 => {
                if attempt.zone_style.is_some() && attempt.time_precision.is_none() {
                    attempt.time_precision = Some(TimePrecision::Minute);
                }
            }
            _ => {}
        }
    }
    attempt.build_composite().map_err(|_| Error::Type("unsupported combination of date-time fields"))
}

struct Formatter {
    key: String,
    formatter: DateTimeFormatter<CompositeFieldSet>,
}

static FORMATTERS: Global<Vec<Formatter>> = Global::new(Vec::new());
const CAPACITY: usize = 16;

fn formatter(args: &Args) -> Result<&'static DateTimeFormatter<CompositeFieldSet>> {
    let mut key = args.string(0);
    for index in 1..7 {
        key.push(':');
        let value = args.int(index, -9);
        let mut digits = [0u8; 4];
        let text = small(value, &mut digits);
        key.push_str(text);
    }
    let cache = FORMATTERS.get();
    let index = match cache.iter().position(|f| f.key == key) {
        Some(index) => index,
        None => {
            let locale = locale(args)?;
            let formatter = DateTimeFormatter::try_new_unstable(
                &HostProvider.as_deserializing(),
                prefs(args, &locale),
                field_set(args)?,
            )
            .map_err(|_| Error::Range("Intl date-time data is missing for this locale"))?;
            if cache.len() == CAPACITY {
                cache.remove(0);
            }
            cache.push(Formatter { key, formatter });
            cache.len() - 1
        }
    };
    Ok(&cache[index].formatter)
}

/// A small integer (-99..=999) as text, without core::fmt.
fn small(value: i32, buffer: &mut [u8; 4]) -> &str {
    let mut n = value.unsigned_abs().min(999);
    let mut at = 4;
    loop {
        at -= 1;
        buffer[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 || at == 1 {
            break;
        }
    }
    if value < 0 {
        at -= 1;
        buffer[at] = b'-';
    }
    core::str::from_utf8(&buffer[at..]).unwrap_or("")
}

/// The time zone for zone names, by IANA id; the offset alone otherwise.
fn time_zone(id: Option<String>) -> Result<TimeZone> {
    let Some(id) = id else {
        return Ok(TimeZone::UNKNOWN);
    };
    let parser = IanaParser::try_new_unstable(&HostProvider.as_deserializing())
        .map_err(|_| Error::Range("Intl time zone data is missing"))?;
    Ok(parser.as_borrowed().parse(&id))
}

const DAY_MS: f64 = 86_400_000.0;

/// The ISO date and time of `epoch` milliseconds at `offset` seconds.
fn local(epoch: f64, offset: f64) -> Result<(Date<Iso>, Time)> {
    let local = epoch + offset * 1000.0;
    let days = libm_floor(local / DAY_MS);
    let ms = local - days * DAY_MS;
    let (year, month, day) = civil_from_days(days as i64);
    let date = Date::try_new_iso(year as i32, month, day).map_err(|_| Error::Range("Invalid time value"))?;
    let ms = ms as u32;
    let time = Time::try_new(
        (ms / 3_600_000) as u8,
        (ms / 60_000 % 60) as u8,
        (ms / 1000 % 60) as u8,
        (ms % 1000) * 1_000_000,
    )
    .map_err(|_| Error::Range("Invalid time value"))?;
    Ok((date, time))
}

fn libm_floor(value: f64) -> f64 {
    let truncated = value as i64 as f64;
    if truncated > value { truncated - 1.0 } else { truncated }
}

/// The proleptic Gregorian date of a day count from 1970-01-01 (Howard
/// Hinnant's civil_from_days).
fn civil_from_days(days: i64) -> (i64, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn zoned(args: &Args, epoch_index: usize) -> Result<ZonedDateTime<Iso, icu_time::TimeZoneInfo<icu_time::zone::models::AtTime>>> {
    let epoch = args.number(epoch_index);
    let offset = args.number(epoch_index + 1);
    if epoch.is_nan() {
        return Err(Error::Range("Invalid time value"));
    }
    let offset = if offset.is_nan() { 0.0 } else { offset };
    let (date, time) = local(epoch, offset)?;
    let utc_offset = UtcOffset::try_from_seconds(offset as i32).map_err(|_| Error::Range("Invalid time zone offset"))?;
    // Only time zone names need the zone's identity (and the IANA
    // parser's 9.5 KB of data).
    let zone = if args.int(4, -1) >= 0 { time_zone(args.text(epoch_index + 2))? } else { TimeZone::UNKNOWN };
    let timestamp = ZoneNameTimestamp::from_zoned_date_time(ZonedDateTime { date, time, zone: utc_offset });
    Ok(ZonedDateTime {
        date,
        time,
        zone: zone.with_offset(Some(utc_offset)).with_zone_name_timestamp(timestamp),
    })
}

/// The ECMA-402 parts of ICU4X's datetime parts: a second's fraction is
/// its own `fractionalSecond` part after a literal separator.
fn flatten(collector: &Collector) -> Vec<(&'static str, String)> {
    let text = &collector.text;
    let kind_at = |index: usize| -> Option<&'static str> {
        let field = collector.innermost(index, "datetime");
        if field == Some("second") {
            match collector.innermost(index, "decimal") {
                Some("fraction") => return Some("fractionalSecond"),
                Some("decimal") => return None,
                _ => {}
            }
        }
        field
    };
    let mut out = Vec::new();
    let mut at = 0;
    let mut run: Option<&'static str> = None;
    for (index, _) in text.char_indices().chain(core::iter::once((text.len(), ' '))) {
        let kind = if index < text.len() { kind_at(index) } else { Some("") };
        if index > at && kind != run {
            out.push((run.unwrap_or("literal"), String::from(&text[at..index])));
            at = index;
        }
        if index == at {
            run = kind;
        }
    }
    out
}

fn format(args: &Args, parts: bool) -> Result<String> {
    let formatter = formatter(args)?;
    let input = zoned(args, 7)?;
    let collector = collect(&formatter.format(&input));
    if !parts {
        return Ok(collector.text);
    }
    let mut out = String::new();
    for (kind, value) in flatten(&collector) {
        if !out.is_empty() {
            out.push('\x1e');
        }
        out.push_str(kind);
        out.push('\x1f');
        out.push_str(&value);
    }
    Ok(out)
}

/// The locale's default calendar (ICU4X's preference data).
fn default_calendar(args: &Args) -> Result<String> {
    let locale = locale(args)?;
    let kind = AnyCalendarKind::try_new_with_buffer_provider(&HostProvider, (&locale).into()).map_err(|_| DATA)?;
    Ok(String::from(calendar_id(kind)))
}

/// The calendar a formatter for the locale uses.
fn resolved_calendar(args: &Args) -> Result<String> {
    let formatter = formatter(args)?;
    Ok(String::from(calendar_id(formatter.calendar().kind())))
}

/// The locale's hour cycle (with operand 6's preference): found by
/// formatting 00:30 and 13:30 with hours and minutes.
fn hour_cycle(args: &Args) -> Result<String> {
    let locale = locale(args)?;
    let mut builder = FieldSetBuilder::new();
    builder.length = Some(Length::Short);
    builder.time_precision = Some(TimePrecision::Minute);
    let field_set = builder.build_composite().map_err(|_| DATA)?;
    let formatter = DateTimeFormatter::try_new_unstable(&HostProvider.as_deserializing(), prefs(args, &locale), field_set)
        .map_err(|_| DATA)?;
    let hour = |h: u8| -> Result<String> {
        let date = Date::try_new_iso(2000, 1, 1).map_err(|_| DATA)?;
        let time = Time::try_new(h, 30, 0, 0).map_err(|_| DATA)?;
        let offset = UtcOffset::zero();
        let input = ZonedDateTime {
            date,
            time,
            zone: TimeZone::UNKNOWN
                .with_offset(Some(offset))
                .with_zone_name_timestamp(ZoneNameTimestamp::from_zoned_date_time(ZonedDateTime { date, time, zone: offset })),
        };
        let collector = collect(&formatter.format(&input));
        let mut digits = String::new();
        for (kind, value) in flatten(&collector) {
            if kind == "hour" {
                digits.extend(value.chars().filter_map(|c| c.to_digit(10)).map(|d| char::from(b'0' + d as u8)));
            }
        }
        Ok(digits)
    };
    let afternoon = hour(13)?;
    let midnight = hour(0)?;
    let cycle = if afternoon.ends_with("13") {
        if midnight.ends_with("24") { "h24" } else { "h23" }
    } else if midnight.ends_with("12") {
        "h12"
    } else {
        "h11"
    };
    Ok(String::from(cycle))
}
