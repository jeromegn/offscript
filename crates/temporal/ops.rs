//! The operations. Numbers must match the `OP_` constants in src/temporal.js.

use crate::zones::HostZones;
use crate::{Args, Kind, Result, Value, range, type_error};
use alloc::string::String;
use alloc::vec;
use core::cmp::Ordering;
use temporal_rs::fields::{CalendarFields, DateTimeFields, YearMonthCalendarFields, ZonedDateTimeFields};
use temporal_rs::options::{
    DifferenceSettings, Disambiguation, DisplayCalendar, DisplayOffset, DisplayTimeZone,
    OffsetDisambiguation, Overflow, RelativeTo, RoundingIncrement, RoundingMode, RoundingOptions,
    ToStringRoundingOptions, Unit,
};
use temporal_rs::parsed_intermediates::ParsedZonedDateTime;
use temporal_rs::partial::{PartialDate, PartialDateTime, PartialTime, PartialYearMonth, PartialZonedDateTime};
use timezone_provider::provider::TransitionDirection;
use temporal_rs::parsers::Precision;
use timezone_provider::provider::{NormalizedId, ResolvedId, TimeZoneId};
use temporal_rs::{
    Calendar, Duration, Instant, MonthCode, PlainDate, PlainDateTime, PlainMonthDay, PlainTime,
    PlainYearMonth, TimeZone, UtcOffset, ZonedDateTime,
};

/// A copy of a Temporal object (CreateTemporalX from another's slots).
pub const COPY: u32 = 1;

pub const INSTANT_NEW: u32 = 100;
pub const INSTANT_FROM_STRING: u32 = 101;
pub const INSTANT_FROM_EPOCH_MILLISECONDS: u32 = 102;
pub const INSTANT_ADD: u32 = 103;
pub const INSTANT_DIFFERENCE: u32 = 104;
pub const INSTANT_ROUND: u32 = 105;
pub const INSTANT_COMPARE: u32 = 106;
pub const INSTANT_TO_STRING: u32 = 107;
pub const INSTANT_TO_ZONED: u32 = 108;

pub const DURATION_NEW: u32 = 200;
pub const DURATION_FROM_STRING: u32 = 201;
pub const DURATION_NEGATE: u32 = 202;
pub const DURATION_ABS: u32 = 203;
pub const DURATION_SIGN: u32 = 204;
pub const DURATION_ADD: u32 = 205;
pub const DURATION_ROUND: u32 = 206;
pub const DURATION_TOTAL: u32 = 207;
pub const DURATION_TO_STRING: u32 = 208;
pub const DURATION_COMPARE: u32 = 209;
pub const RELATIVE_TO_FROM_STRING: u32 = 210;

pub const DATE_NEW: u32 = 300;
pub const DATE_FROM_STRING: u32 = 301;
pub const DATE_FROM_FIELDS: u32 = 302;
pub const DATE_WITH: u32 = 303;
pub const DATE_ADD: u32 = 304;
pub const DATE_DIFFERENCE: u32 = 305;
pub const DATE_COMPARE: u32 = 306;
pub const DATE_TO_STRING: u32 = 307;
pub const DATE_TO_DATE_TIME: u32 = 308;
pub const DATE_TO_YEAR_MONTH: u32 = 309;
pub const DATE_TO_MONTH_DAY: u32 = 310;
pub const DATE_TO_ZONED: u32 = 311;
/// A calendar field of any Temporal object with a date (`CalendarField`).
pub const CALENDAR_FIELD: u32 = 312;
/// The date of any Temporal object with one.
pub const DATE_OF: u32 = 313;

pub const TIME_NEW: u32 = 400;
pub const TIME_FROM_STRING: u32 = 401;
pub const TIME_FROM_FIELDS: u32 = 402;
pub const TIME_WITH: u32 = 403;
pub const TIME_ADD: u32 = 404;
pub const TIME_DIFFERENCE: u32 = 405;
pub const TIME_ROUND: u32 = 406;
pub const TIME_COMPARE: u32 = 407;
pub const TIME_TO_STRING: u32 = 408;
/// The time of any Temporal object with one.
pub const TIME_OF: u32 = 409;

pub const DATE_TIME_NEW: u32 = 500;
pub const DATE_TIME_FROM_STRING: u32 = 501;
pub const DATE_TIME_FROM_FIELDS: u32 = 502;
pub const DATE_TIME_WITH: u32 = 503;
pub const DATE_TIME_ADD: u32 = 504;
pub const DATE_TIME_DIFFERENCE: u32 = 505;
pub const DATE_TIME_ROUND: u32 = 506;
pub const DATE_TIME_COMPARE: u32 = 507;
pub const DATE_TIME_TO_STRING: u32 = 508;
pub const DATE_TIME_WITH_TIME: u32 = 509;
pub const DATE_TIME_TO_ZONED: u32 = 510;
/// The date-time of any Temporal object with a date (midnight for dates).
pub const DATE_TIME_OF: u32 = 511;

pub const YEAR_MONTH_NEW: u32 = 600;
pub const YEAR_MONTH_FROM_STRING: u32 = 601;
pub const YEAR_MONTH_FROM_FIELDS: u32 = 602;
pub const YEAR_MONTH_WITH: u32 = 603;
pub const YEAR_MONTH_ADD: u32 = 604;
pub const YEAR_MONTH_DIFFERENCE: u32 = 605;
pub const YEAR_MONTH_COMPARE: u32 = 606;
pub const YEAR_MONTH_TO_STRING: u32 = 607;
pub const YEAR_MONTH_TO_DATE: u32 = 608;

pub const MONTH_DAY_NEW: u32 = 700;
pub const MONTH_DAY_FROM_STRING: u32 = 701;
pub const MONTH_DAY_FROM_FIELDS: u32 = 702;
pub const MONTH_DAY_WITH: u32 = 703;
pub const MONTH_DAY_TO_STRING: u32 = 704;
pub const MONTH_DAY_TO_DATE: u32 = 705;

pub const ZONED_NEW: u32 = 800;
pub const ZONED_PARSE: u32 = 801;
pub const ZONED_FROM_STRING: u32 = 802;
pub const ZONED_FROM_FIELDS: u32 = 803;
pub const ZONED_WITH: u32 = 804;
pub const ZONED_ADD: u32 = 805;
pub const ZONED_DIFFERENCE: u32 = 806;
pub const ZONED_ROUND: u32 = 807;
pub const ZONED_EQUALS: u32 = 808;
pub const ZONED_COMPARE: u32 = 809;
pub const ZONED_TO_STRING: u32 = 810;
/// A time or zone field of a ZonedDateTime (`zoned_field`).
pub const ZONED_FIELD: u32 = 811;
pub const ZONED_WITH_TIME: u32 = 812;
pub const ZONED_WITH_ZONE: u32 = 813;
pub const ZONED_START_OF_DAY: u32 = 814;
pub const ZONED_TRANSITION: u32 = 815;

pub const ZONE_FROM_STRING: u32 = 900;
/// A time zone constructor argument: an identifier only.
pub const ZONE_FROM_IDENTIFIER: u32 = 906;
pub const CALENDAR_FROM_STRING: u32 = 907;
/// The current time as a ZonedDateTime (0), PlainDateTime (1), PlainDate
/// (2) or PlainTime (3) in a time zone.
pub const NOW_PLAIN: u32 = 908;
pub const NOW_ZONE_ID: u32 = 909;
pub const ZONE_IDENTIFIER: u32 = 901;
pub const ZONE_EQUALS: u32 = 902;
pub const NOW_INSTANT: u32 = 903;
pub const NOW_ZONE: u32 = 904;
/// ParseDateTimeUTCOffset: an offset string's nanoseconds.
pub const OFFSET_PARSE: u32 = 905;

pub fn run(op: u32, args: &mut Args) -> Result<Value> {
    match op {
        COPY => {
            let Some(kind) = args.kind() else {
                return type_error("Not a Temporal object");
            };
            Ok(Value::Object(kind, args.fields(kind)))
        }
        INSTANT_NEW => {
            let ms = args.number();
            let ns = args.number();
            instant(&instant_from_parts(ms, ns)?)
        }
        INSTANT_FROM_STRING => instant(&Instant::from_utf8(args.text()?.as_bytes())?),
        INSTANT_FROM_EPOCH_MILLISECONDS => {
            let ms = args.number();
            if !ms.is_finite() || ms.abs() > 8.64e15 {
                return range("Instant out of range");
            }
            instant(&Instant::from_epoch_milliseconds(ms as i64)?)
        }
        INSTANT_ADD => {
            let this = to_instant(&args.record(Kind::Instant)?)?;
            let duration = to_duration(&args.record(Kind::Duration)?)?;
            let result = if args.number() < 0.0 { this.subtract(&duration)? } else { this.add(&duration)? };
            instant(&result)
        }
        INSTANT_DIFFERENCE => {
            let this = to_instant(&args.record(Kind::Instant)?)?;
            let other = to_instant(&args.record(Kind::Instant)?)?;
            let since = args.number() != 0.0;
            let settings = difference_settings(args)?;
            let result = if since { this.since(&other, settings)? } else { this.until(&other, settings)? };
            duration(&result)
        }
        INSTANT_ROUND => {
            let this = to_instant(&args.record(Kind::Instant)?)?;
            let mut options = RoundingOptions::default();
            options.smallest_unit = unit(args)?;
            options.rounding_mode = rounding_mode(args)?;
            options.increment = increment(args)?;
            instant(&this.round(options)?)
        }
        INSTANT_COMPARE => {
            let one = to_instant(&args.record(Kind::Instant)?)?;
            let two = to_instant(&args.record(Kind::Instant)?)?;
            Ok(ordering(one.as_i128().cmp(&two.as_i128())))
        }
        INSTANT_TO_STRING => {
            let this = to_instant(&args.record(Kind::Instant)?)?;
            let zone = optional_zone(args)?;
            let options = to_string_options(args)?;
            Ok(Value::Text(this.to_ixdtf_string_with_provider(zone, options, &HostZones)?))
        }
        INSTANT_TO_ZONED => {
            let this = to_instant(&args.record(Kind::Instant)?)?;
            let zone = zone(args)?;
            zoned(&this.to_zoned_date_time_iso_with_provider(zone, &HostZones)?)
        }

        DURATION_NEW => {
            let mut fields = [0.0; 10];
            for field in &mut fields {
                *field = args.number();
            }
            duration(&to_duration(&fields)?)
        }
        DURATION_FROM_STRING => duration(&Duration::from_utf8(args.text()?.as_bytes())?),
        DURATION_NEGATE => duration(&to_duration(&args.record(Kind::Duration)?)?.negated()),
        DURATION_ABS => duration(&to_duration(&args.record(Kind::Duration)?)?.abs()),
        DURATION_SIGN => Ok(Value::Number(f64::from(
            to_duration(&args.record(Kind::Duration)?)?.sign() as i8,
        ))),
        DURATION_ADD => {
            let this = to_duration(&args.record(Kind::Duration)?)?;
            let other = to_duration(&args.record(Kind::Duration)?)?;
            let result = if args.number() < 0.0 { this.subtract(&other)? } else { this.add(&other)? };
            duration(&result)
        }
        DURATION_ROUND => {
            let this = to_duration(&args.record(Kind::Duration)?)?;
            let mut options = RoundingOptions::default();
            options.largest_unit = unit(args)?;
            options.smallest_unit = unit(args)?;
            options.rounding_mode = rounding_mode(args)?;
            options.increment = increment(args)?;
            let relative_to = relative_to(args)?;
            duration(&this.round_with_provider(options, relative_to, &HostZones)?)
        }
        DURATION_TOTAL => {
            let this = to_duration(&args.record(Kind::Duration)?)?;
            let Some(unit) = unit(args)? else {
                return range("unit is required");
            };
            let relative_to = relative_to(args)?;
            if relative_to.is_none() {
                if let Some(total) = exact_total(&this, unit) {
                    return Ok(Value::Number(total));
                }
            }
            Ok(Value::Number(this.total_with_provider(unit, relative_to, &HostZones)?.as_inner()))
        }
        DURATION_TO_STRING => {
            let this = to_duration(&args.record(Kind::Duration)?)?;
            let options = to_string_options(args)?;
            Ok(Value::Text(this.as_temporal_string(options)?))
        }
        DURATION_COMPARE => {
            let one = to_duration(&args.record(Kind::Duration)?)?;
            let two = to_duration(&args.record(Kind::Duration)?)?;
            let relative_to = relative_to(args)?;
            Ok(ordering(one.compare_with_provider(&two, relative_to, &HostZones)?))
        }

        DATE_NEW => {
            let fields = args.fields(Kind::PlainDate);
            date(&to_date(&fields)?)
        }
        DATE_FROM_STRING => date(&PlainDate::from_utf8(args.text()?.as_bytes())?),
        DATE_FROM_FIELDS => {
            let calendar_fields = calendar_fields(args)?;
            let overflow = overflow(args);
            date(&PlainDate::from_partial(PartialDate { calendar_fields, calendar: Calendar::ISO }, overflow)?)
        }
        DATE_WITH => {
            let this = to_date(&args.record(Kind::PlainDate)?)?;
            let fields = calendar_fields(args)?;
            let overflow = overflow(args);
            date(&this.with(fields, overflow)?)
        }
        DATE_ADD => {
            let this = to_date(&args.record(Kind::PlainDate)?)?;
            let duration = to_duration(&args.record(Kind::Duration)?)?;
            let negative = args.number() < 0.0;
            let overflow = overflow(args);
            let result = if negative { this.subtract(&duration, overflow)? } else { this.add(&duration, overflow)? };
            date(&result)
        }
        DATE_DIFFERENCE => {
            let this = to_date(&args.record(Kind::PlainDate)?)?;
            let other = to_date(&args.record(Kind::PlainDate)?)?;
            let since = args.number() != 0.0;
            let settings = difference_settings(args)?;
            let result = if since { this.since(&other, settings)? } else { this.until(&other, settings)? };
            duration(&result)
        }
        DATE_COMPARE => {
            let one = to_date(&args.record(Kind::PlainDate)?)?;
            let two = to_date(&args.record(Kind::PlainDate)?)?;
            Ok(ordering(one.compare_iso(&two)))
        }
        DATE_TO_STRING => {
            let this = to_date(&args.record(Kind::PlainDate)?)?;
            Ok(Value::Text(this.to_ixdtf_string(display_calendar(args)?)))
        }
        DATE_TO_DATE_TIME => {
            let this = to_date(&args.record(Kind::PlainDate)?)?;
            let time = optional_time(args)?;
            date_time(&this.to_plain_date_time(time)?)
        }
        DATE_TO_ZONED => {
            let this = to_date(&args.record(Kind::PlainDate)?)?;
            let zone = zone(args)?;
            let time = optional_time(args)?;
            zoned(&this.to_zoned_date_time_with_provider(zone, time, &HostZones)?)
        }
        CALENDAR_FIELD => {
            if args.peek_kind() == Some(Kind::PlainYearMonth) {
                let this = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
                let which = args.number() as i32;
                return year_month_field(&this, which);
            }
            let this = date_of(args)?;
            let which = args.number() as i32;
            calendar_field(&this, which)
        }
        DATE_TO_YEAR_MONTH => year_month(&to_date(&args.record(Kind::PlainDate)?)?.to_plain_year_month()?),
        DATE_TO_MONTH_DAY => month_day(&to_date(&args.record(Kind::PlainDate)?)?.to_plain_month_day()?),
        DATE_OF => date(&date_of(args)?),

        TIME_NEW => {
            let fields = args.fields(Kind::PlainTime);
            time(&to_time_checked(&fields)?)
        }
        TIME_FROM_STRING => time(&PlainTime::from_utf8(args.text()?.as_bytes())?),
        TIME_FROM_FIELDS => {
            let overflow_code = args.optional();
            let partial = partial_time(args, overflow_code)?;
            time(&PlainTime::from_partial(partial, overflow_of(overflow_code))?)
        }
        TIME_WITH => {
            let this = to_time(&args.record(Kind::PlainTime)?)?;
            let overflow_code = args.optional();
            let partial = partial_time(args, overflow_code)?;
            time(&this.with(partial, overflow_of(overflow_code))?)
        }
        TIME_ADD => {
            let this = to_time(&args.record(Kind::PlainTime)?)?;
            let duration = to_duration(&args.record(Kind::Duration)?)?;
            let result = if args.number() < 0.0 { this.subtract(&duration)? } else { this.add(&duration)? };
            time(&result)
        }
        TIME_DIFFERENCE => {
            let this = to_time(&args.record(Kind::PlainTime)?)?;
            let other = to_time(&args.record(Kind::PlainTime)?)?;
            let since = args.number() != 0.0;
            let settings = difference_settings(args)?;
            let result = if since { this.since(&other, settings)? } else { this.until(&other, settings)? };
            duration(&result)
        }
        TIME_ROUND => {
            let this = to_time(&args.record(Kind::PlainTime)?)?;
            let mut options = RoundingOptions::default();
            options.smallest_unit = unit(args)?;
            options.rounding_mode = rounding_mode(args)?;
            options.increment = increment(args)?;
            time(&this.round(options)?)
        }
        TIME_COMPARE => {
            let one = args.record(Kind::PlainTime)?;
            let two = args.record(Kind::PlainTime)?;
            Ok(ordering(compare_fields(&one[..6], &two[..6])))
        }
        TIME_TO_STRING => {
            let this = to_time(&args.record(Kind::PlainTime)?)?;
            let options = to_string_options(args)?;
            Ok(Value::Text(this.to_ixdtf_string(options)?))
        }
        TIME_OF => time(&date_time_of(args)?.to_plain_time()),

        DATE_TIME_NEW => {
            let fields = args.fields(Kind::PlainDateTime);
            date_time(&to_date_time_checked(&fields)?)
        }
        DATE_TIME_FROM_STRING => date_time(&PlainDateTime::from_utf8(args.text()?.as_bytes())?),
        DATE_TIME_FROM_FIELDS => {
            let calendar_fields = calendar_fields(args)?;
            let overflow_code = args.optional();
            let time = partial_time(args, overflow_code)?;
            let partial = PartialDateTime { fields: DateTimeFields { calendar_fields, time }, calendar: Calendar::ISO };
            date_time(&PlainDateTime::from_partial(partial, overflow_of(overflow_code))?)
        }
        DATE_TIME_WITH => {
            let this = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let calendar_fields = calendar_fields(args)?;
            let overflow_code = args.optional();
            let time = partial_time(args, overflow_code)?;
            date_time(&this.with(DateTimeFields { calendar_fields, time }, overflow_of(overflow_code))?)
        }
        DATE_TIME_ADD => {
            let this = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let duration = to_duration(&args.record(Kind::Duration)?)?;
            let negative = args.number() < 0.0;
            let overflow = overflow(args);
            let result = if negative { this.subtract(&duration, overflow)? } else { this.add(&duration, overflow)? };
            date_time(&result)
        }
        DATE_TIME_DIFFERENCE => {
            let this = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let other = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let since = args.number() != 0.0;
            let settings = difference_settings(args)?;
            let result = if since { this.since(&other, settings)? } else { this.until(&other, settings)? };
            duration(&result)
        }
        DATE_TIME_ROUND => {
            let this = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let mut options = RoundingOptions::default();
            options.smallest_unit = unit(args)?;
            options.rounding_mode = rounding_mode(args)?;
            options.increment = increment(args)?;
            date_time(&this.round(options)?)
        }
        DATE_TIME_COMPARE => {
            let one = args.record(Kind::PlainDateTime)?;
            let two = args.record(Kind::PlainDateTime)?;
            Ok(ordering(compare_fields(&one[..9], &two[..9])))
        }
        DATE_TIME_TO_STRING => {
            let this = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let options = to_string_options(args)?;
            let display = display_calendar(args)?;
            Ok(Value::Text(this.to_ixdtf_string(options, display)?))
        }
        DATE_TIME_WITH_TIME => {
            let this = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let time = optional_time(args)?;
            date_time(&this.with_time(time)?)
        }
        DATE_TIME_TO_ZONED => {
            let this = to_date_time(&args.record(Kind::PlainDateTime)?)?;
            let zone = zone(args)?;
            let disambiguation = disambiguation(args)?;
            zoned(&this.to_zoned_date_time_with_provider(zone, disambiguation, &HostZones)?)
        }
        DATE_TIME_OF => date_time(&date_time_of(args)?),

        YEAR_MONTH_NEW => {
            let fields = args.fields(Kind::PlainYearMonth);
            year_month(&to_year_month(&fields)?)
        }
        YEAR_MONTH_FROM_STRING => year_month(&PlainYearMonth::from_utf8(args.text()?.as_bytes())?),
        YEAR_MONTH_FROM_FIELDS => {
            let calendar_fields = year_month_fields(args)?;
            let overflow = overflow(args);
            year_month(&PlainYearMonth::from_partial(PartialYearMonth { calendar_fields, calendar: Calendar::ISO }, overflow)?)
        }
        YEAR_MONTH_WITH => {
            let this = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            let fields = year_month_fields(args)?;
            let overflow = overflow(args);
            year_month(&this.with(fields, overflow)?)
        }
        YEAR_MONTH_ADD => {
            let this = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            let duration = to_duration(&args.record(Kind::Duration)?)?;
            let negative = args.number() < 0.0;
            let overflow = overflow(args).unwrap_or(Overflow::Constrain);
            let result = if negative { this.subtract(&duration, overflow)? } else { this.add(&duration, overflow)? };
            year_month(&result)
        }
        YEAR_MONTH_DIFFERENCE => {
            let this = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            let other = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            let since = args.number() != 0.0;
            let settings = difference_settings(args)?;
            let result = if since { this.since(&other, settings)? } else { this.until(&other, settings)? };
            duration(&result)
        }
        YEAR_MONTH_COMPARE => {
            let one = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            let two = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            Ok(ordering(one.compare_iso(&two)))
        }
        YEAR_MONTH_TO_STRING => {
            let this = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            Ok(Value::Text(this.to_ixdtf_string(display_calendar(args)?)))
        }
        YEAR_MONTH_TO_DATE => {
            let this = to_year_month(&args.record(Kind::PlainYearMonth)?)?;
            let day = args.optional().map(saturate_u8);
            let fields = CalendarFields { day, ..CalendarFields::new() };
            date(&this.to_plain_date(Some(fields))?)
        }

        MONTH_DAY_NEW => {
            let fields = args.fields(Kind::PlainMonthDay);
            month_day(&to_month_day(&fields)?)
        }
        MONTH_DAY_FROM_STRING => month_day(&PlainMonthDay::from_utf8(args.text()?.as_bytes())?),
        MONTH_DAY_FROM_FIELDS => {
            let calendar_fields = calendar_fields(args)?;
            let overflow = overflow(args);
            month_day(&PlainMonthDay::from_partial(PartialDate { calendar_fields, calendar: Calendar::ISO }, overflow)?)
        }
        MONTH_DAY_WITH => {
            let this = to_month_day(&args.record(Kind::PlainMonthDay)?)?;
            let fields = calendar_fields(args)?;
            let overflow = overflow(args);
            month_day(&this.with(fields, overflow)?)
        }
        MONTH_DAY_TO_STRING => {
            let this = to_month_day(&args.record(Kind::PlainMonthDay)?)?;
            Ok(Value::Text(this.to_ixdtf_string(display_calendar(args)?)))
        }
        MONTH_DAY_TO_DATE => {
            let this = to_month_day(&args.record(Kind::PlainMonthDay)?)?;
            let year = args.optional().map(saturate_i32);
            let fields = CalendarFields { year, ..CalendarFields::new() };
            date(&this.to_plain_date(Some(fields))?)
        }

        ZONED_NEW => {
            let fields = args.fields(Kind::ZonedDateTime);
            zoned(&to_zoned(&fields)?)
        }
        ZONED_PARSE => {
            ParsedZonedDateTime::from_utf8_with_provider(args.text()?.as_bytes(), &HostZones)?;
            Ok(Value::Undefined)
        }
        ZONED_FROM_STRING => {
            let text = args.text()?;
            let disambiguation = disambiguation(args)?;
            let offset_option = offset_option(args)?.unwrap_or(OffsetDisambiguation::Reject);
            zoned(&ZonedDateTime::from_utf8_with_provider(text.as_bytes(), disambiguation, offset_option, &HostZones)?)
        }
        ZONED_FROM_FIELDS => {
            let calendar_fields = calendar_fields(args)?;
            let overflow_code = args.optional();
            let time = partial_time(args, overflow_code)?;
            let offset = optional_offset(args)?;
            let timezone = Some(zone(args)?);
            let disambiguation = disambiguation(args)?;
            let offset_option = offset_option(args)?;
            let partial = PartialZonedDateTime {
                fields: ZonedDateTimeFields { calendar_fields, time, offset },
                timezone,
                calendar: Calendar::ISO,
            };
            zoned(&ZonedDateTime::from_partial_with_provider(
                partial,
                overflow_of(overflow_code),
                Some(disambiguation),
                offset_option,
                &HostZones,
            )?)
        }
        ZONED_WITH => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let calendar_fields = calendar_fields(args)?;
            let overflow_code = args.optional();
            let time = partial_time(args, overflow_code)?;
            let offset = optional_offset(args)?;
            let disambiguation = disambiguation(args)?;
            let offset_option = offset_option(args)?;
            let fields = ZonedDateTimeFields { calendar_fields, time, offset };
            zoned(&this.with_with_provider(fields, Some(disambiguation), offset_option, overflow_of(overflow_code), &HostZones)?)
        }
        ZONED_ADD => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let duration = to_duration(&args.record(Kind::Duration)?)?;
            let negative = args.number() < 0.0;
            let overflow = overflow(args);
            let result = if negative {
                this.subtract_with_provider(&duration, overflow, &HostZones)?
            } else {
                this.add_with_provider(&duration, overflow, &HostZones)?
            };
            zoned(&result)
        }
        ZONED_DIFFERENCE => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let other = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let since = args.number() != 0.0;
            let settings = difference_settings(args)?;
            let result = if since {
                this.since_with_provider(&other, settings, &HostZones)?
            } else {
                this.until_with_provider(&other, settings, &HostZones)?
            };
            duration(&result)
        }
        ZONED_ROUND => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let mut options = RoundingOptions::default();
            options.smallest_unit = unit(args)?;
            options.rounding_mode = rounding_mode(args)?;
            options.increment = increment(args)?;
            zoned(&this.round_with_provider(options, &HostZones)?)
        }
        ZONED_EQUALS => {
            let one = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let two = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            Ok(Value::Boolean(one.equals_with_provider(&two, &HostZones)?))
        }
        ZONED_COMPARE => {
            let one = to_instant(&args.record(Kind::ZonedDateTime)?)?;
            let two = to_instant(&args.record(Kind::ZonedDateTime)?)?;
            Ok(ordering(one.as_i128().cmp(&two.as_i128())))
        }
        ZONED_TO_STRING => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let options = to_string_options(args)?;
            let display_calendar = display_calendar(args)?;
            let display_offset = if args.code() == Some(1) { DisplayOffset::Never } else { DisplayOffset::Auto };
            let display_time_zone = match args.code() {
                Some(1) => DisplayTimeZone::Never,
                Some(2) => DisplayTimeZone::Critical,
                _ => DisplayTimeZone::Auto,
            };
            Ok(Value::Text(this.to_ixdtf_string_with_provider(
                display_offset,
                display_time_zone,
                display_calendar,
                options,
                &HostZones,
            )?))
        }
        ZONED_FIELD => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let which = args.number() as i32;
            zoned_field(&this, which)
        }
        ZONED_WITH_TIME => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let time = optional_time(args)?;
            zoned(&this.with_plain_time_and_provider(time, &HostZones)?)
        }
        ZONED_WITH_ZONE => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let zone = zone(args)?;
            zoned(&this.with_time_zone_with_provider(zone, &HostZones)?)
        }
        ZONED_START_OF_DAY => zoned(&to_zoned(&args.record(Kind::ZonedDateTime)?)?.start_of_day_with_provider(&HostZones)?),
        ZONED_TRANSITION => {
            let this = to_zoned(&args.record(Kind::ZonedDateTime)?)?;
            let direction = if args.number() == 0.0 { TransitionDirection::Next } else { TransitionDirection::Previous };
            match this.get_time_zone_transition_with_provider(direction, &HostZones)? {
                Some(result) => zoned(&result),
                None => Ok(Value::Null),
            }
        }

        ZONE_FROM_IDENTIFIER => {
            let zone = TimeZone::try_from_identifier_str_with_provider(&args.text()?, &HostZones)?;
            let (kind, a, b) = zone_fields(&zone);
            Ok(Value::Numbers(vec![kind, a, b]))
        }
        NOW_PLAIN => {
            let which = args.number();
            let zone = match optional_zone(args)? {
                Some(zone) => zone,
                None => system_zone(),
            };
            let now = Instant::try_new(crate::zones::now_ns())?;
            let zoned_now = now.to_zoned_date_time_iso_with_provider(zone, &HostZones)?;
            match which as i32 {
                0 => zoned(&zoned_now),
                1 => date_time(&zoned_now.to_plain_date_time()),
                2 => date(&zoned_now.to_plain_date()),
                _ => time(&zoned_now.to_plain_time()),
            }
        }
        NOW_ZONE_ID => Ok(Value::Text(system_zone().identifier_with_provider(&HostZones)?)),

        CALENDAR_FROM_STRING => {
            // ToTemporalCalendarIdentifier for a string: a calendar identifier
            // or the calendar of an ISO string.
            let text = args.text()?;
            let identifier = match temporal_rs::parsers::parse_allowed_calendar_formats(text.as_bytes()) {
                Some([]) => b"iso8601".as_slice(),
                Some(calendar) => calendar,
                None => text.as_bytes(),
            };
            if identifier.eq_ignore_ascii_case(b"iso8601") {
                Ok(Value::Number(0.0))
            } else {
                range("Unsupported calendar: only iso8601 is available")
            }
        }

        RELATIVE_TO_FROM_STRING => {
            match RelativeTo::try_from_str_with_provider(&args.text()?, &HostZones)? {
                RelativeTo::PlainDate(value) => date(&value),
                RelativeTo::ZonedDateTime(value) => zoned(&value),
            }
        }

        ZONE_FROM_STRING => {
            // ToTemporalTimeZoneIdentifier for a string: an identifier, or
            // the time zone of an ISO date-time string.
            let text = args.text()?;
            let zone = TimeZone::try_from_str_with_provider(&text, &HostZones)?;
            let (kind, a, b) = zone_fields(&zone);
            Ok(Value::Numbers(vec![kind, a, b]))
        }
        ZONE_IDENTIFIER => {
            let zone = zone(args)?;
            Ok(Value::Text(zone.identifier_with_provider(&HostZones)?))
        }
        ZONE_EQUALS => {
            let one = zone(args)?;
            let two = zone(args)?;
            let one = one.primary_identifier_with_provider(&HostZones)?;
            let two = two.primary_identifier_with_provider(&HostZones)?;
            Ok(Value::Boolean(zone_fields(&one).0 == zone_fields(&two).0 && zone_fields(&one).1 == zone_fields(&two).1))
        }
        OFFSET_PARSE => {
            let offset = UtcOffset::from_utf8(args.text()?.as_bytes())?;
            Ok(Value::Number(offset.nanoseconds() as f64))
        }
        NOW_INSTANT => instant(&Instant::try_new(crate::zones::now_ns())?),
        NOW_ZONE => {
            let (kind, a, b) = zone_fields(&system_zone());
            Ok(Value::Numbers(vec![kind, a, b]))
        }
        _ => type_error("Unknown Temporal operation"),
    }
}

// ==== Conversions between records and temporal_rs values ====

fn ordering(ordering: Ordering) -> Value {
    Value::Number(match ordering {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    })
}

const NS_PER_MS: i128 = 1_000_000;

fn instant_from_parts(ms: f64, ns: f64) -> Result<Instant> {
    if !ms.is_finite() || !ns.is_finite() || ms.abs() > 1e16 {
        return range("Instant out of range");
    }
    Ok(Instant::try_new(ms as i128 * NS_PER_MS + ns as i128)?)
}

fn epoch_parts(ns: i128) -> (f64, f64) {
    (ns.div_euclid(NS_PER_MS) as f64, ns.rem_euclid(NS_PER_MS) as f64)
}

pub fn to_instant(fields: &[f64; 10]) -> Result<Instant> {
    instant_from_parts(fields[0], fields[1])
}

pub fn instant(value: &Instant) -> Result<Value> {
    let (ms, ns) = epoch_parts(value.as_i128());
    let mut fields = [0.0; 10];
    fields[0] = ms;
    fields[1] = ns;
    Ok(Value::Object(Kind::Instant, fields))
}

/// An integral Number as i64; anything that does not fit is out of the
/// range of a valid duration field.
fn duration_i64(value: f64) -> Result<i64> {
    if !value.is_finite() || value.abs() >= 9.2e18 || value != (value as i128) as f64 {
        return range("Duration field out of range");
    }
    Ok(value as i64)
}

fn duration_i128(value: f64) -> Result<i128> {
    if !value.is_finite() || value.abs() >= 1.0e38 || value != (value as i128) as f64 {
        return range("Duration field out of range");
    }
    Ok(value as i128)
}

pub fn to_duration(fields: &[f64; 10]) -> Result<Duration> {
    Ok(Duration::new(
        duration_i64(fields[0])?,
        duration_i64(fields[1])?,
        duration_i64(fields[2])?,
        duration_i64(fields[3])?,
        duration_i64(fields[4])?,
        duration_i64(fields[5])?,
        duration_i64(fields[6])?,
        duration_i64(fields[7])?,
        duration_i128(fields[8])?,
        duration_i128(fields[9])?,
    )?)
}

/// A zero field is +0, never -0: Temporal stores mathematical values.
fn number(value: i128) -> f64 {
    if value == 0 { 0.0 } else { value as f64 }
}

pub fn duration(value: &Duration) -> Result<Value> {
    Ok(Value::Object(
        Kind::Duration,
        [
            number(value.years().into()),
            number(value.months().into()),
            number(value.weeks().into()),
            number(value.days().into()),
            number(value.hours().into()),
            number(value.minutes().into()),
            number(value.seconds().into()),
            number(value.milliseconds().into()),
            number(value.microseconds()),
            number(value.nanoseconds()),
        ],
    ))
}

/// A time zone record: kind 0 for an offset (minutes), 1 for a named zone
/// (normalized and resolved ids).
pub fn zone_fields(zone: &TimeZone) -> (f64, f64, f64) {
    match zone {
        TimeZone::UtcOffset(offset) => (0.0, f64::from(offset.minutes()), 0.0),
        TimeZone::IanaIdentifier(id) => (1.0, id.normalized.0 as f64, id.resolved.0 as f64),
    }
}

fn zone_from_fields(kind: f64, a: f64, b: f64) -> Result<TimeZone> {
    if kind == 0.0 {
        if !(-1440.0..=1440.0).contains(&a) {
            return range("Invalid time zone offset");
        }
        Ok(TimeZone::UtcOffset(UtcOffset::from_minutes(a as i16)))
    } else if kind == 1.0 {
        Ok(TimeZone::IanaIdentifier(TimeZoneId {
            normalized: NormalizedId(a as usize),
            resolved: ResolvedId(b as usize),
        }))
    } else {
        type_error("Invalid time zone")
    }
}

/// The next three operands, a time zone record.
pub fn zone(args: &mut Args) -> Result<TimeZone> {
    let kind = args.number();
    let a = args.number();
    let b = args.number();
    zone_from_fields(kind, a, b)
}

/// A time zone record, or undefined (a NaN kind, then two ignored operands).
pub fn optional_zone(args: &mut Args) -> Result<Option<TimeZone>> {
    let kind = args.number();
    let a = args.number();
    let b = args.number();
    if kind.is_nan() {
        return Ok(None);
    }
    zone_from_fields(kind, a, b).map(Some)
}

pub fn to_date(fields: &[f64; 10]) -> Result<PlainDate> {
    Ok(PlainDate::try_new_iso(saturate_i32(fields[0]), saturate_u8(fields[1]), saturate_u8(fields[2]))?)
}

fn require_iso(calendar: &Calendar) -> Result<()> {
    if calendar.is_iso() { Ok(()) } else { range("Unsupported calendar: only iso8601 is available") }
}

pub fn date(value: &PlainDate) -> Result<Value> {
    require_iso(value.calendar())?;
    let mut fields = [0.0; 10];
    fields[..4].copy_from_slice(&[f64::from(value.year()), f64::from(value.month()), f64::from(value.day()), 0.0]);
    Ok(Value::Object(Kind::PlainDate, fields))
}

fn compare_fields(one: &[f64], two: &[f64]) -> Ordering {
    for (a, b) in one.iter().zip(two) {
        match a.partial_cmp(b) {
            Some(Ordering::Equal) | None => {}
            Some(order) => return order,
        }
    }
    Ordering::Equal
}

/// A field that an earlier ToIntegerWithTruncation produced, saturated to
/// the type's range: anything outside it is out of range for the field too.
fn saturate_u8(value: f64) -> u8 {
    if value.is_nan() { 0 } else { value.clamp(0.0, 255.0) as u8 }
}

fn saturate_u16(value: f64) -> u16 {
    if value.is_nan() { 0 } else { value.clamp(0.0, 65535.0) as u16 }
}

fn saturate_i32(value: f64) -> i32 {
    value as i32
}

pub fn to_time(fields: &[f64; 10]) -> Result<PlainTime> {
    Ok(PlainTime::try_new(
        saturate_u8(fields[0]),
        saturate_u8(fields[1]),
        saturate_u8(fields[2]),
        saturate_u16(fields[3]),
        saturate_u16(fields[4]),
        saturate_u16(fields[5]),
    )?)
}

/// IsValidTime for constructor arguments, which may be negative.
fn to_time_checked(fields: &[f64; 10]) -> Result<PlainTime> {
    if fields[..6].iter().any(|value| *value < 0.0) {
        return range("Time field out of range");
    }
    to_time(fields)
}

pub fn time(value: &PlainTime) -> Result<Value> {
    let mut fields = [0.0; 10];
    fields[..6].copy_from_slice(&[
        f64::from(value.hour()),
        f64::from(value.minute()),
        f64::from(value.second()),
        f64::from(value.millisecond()),
        f64::from(value.microsecond()),
        f64::from(value.nanosecond()),
    ]);
    Ok(Value::Object(Kind::PlainTime, fields))
}

pub fn to_date_time(fields: &[f64; 10]) -> Result<PlainDateTime> {
    Ok(PlainDateTime::try_new_iso(
        saturate_i32(fields[0]),
        saturate_u8(fields[1]),
        saturate_u8(fields[2]),
        saturate_u8(fields[3]),
        saturate_u8(fields[4]),
        saturate_u8(fields[5]),
        saturate_u16(fields[6]),
        saturate_u16(fields[7]),
        saturate_u16(fields[8]),
    )?)
}

fn to_date_time_checked(fields: &[f64; 10]) -> Result<PlainDateTime> {
    if fields[3..9].iter().any(|value| *value < 0.0) {
        return range("Time field out of range");
    }
    to_date_time(fields)
}

pub fn date_time(value: &PlainDateTime) -> Result<Value> {
    require_iso(value.calendar())?;
    let mut fields = [0.0; 10];
    fields.copy_from_slice(&[
        f64::from(value.year()),
        f64::from(value.month()),
        f64::from(value.day()),
        f64::from(value.hour()),
        f64::from(value.minute()),
        f64::from(value.second()),
        f64::from(value.millisecond()),
        f64::from(value.microsecond()),
        f64::from(value.nanosecond()),
        0.0,
    ]);
    Ok(Value::Object(Kind::PlainDateTime, fields))
}

/// The date-time of the next operand, any Temporal object with a date.
pub fn date_time_of(args: &mut Args) -> Result<PlainDateTime> {
    let Some(kind) = args.kind() else {
        return type_error("Not a Temporal object");
    };
    let fields = args.fields(kind);
    match kind {
        Kind::PlainDateTime => to_date_time(&fields),
        Kind::ZonedDateTime => Ok(to_zoned(&fields)?.to_plain_date_time()),
        Kind::PlainDate => Ok(to_date(&fields)?.to_plain_date_time(None)?),
        _ => type_error("Not a Temporal object with a date"),
    }
}

/// The date of the next operand, any Temporal object with a date.
pub fn date_of(args: &mut Args) -> Result<PlainDate> {
    let Some(kind) = args.kind() else {
        return type_error("Not a Temporal object");
    };
    let fields = args.fields(kind);
    match kind {
        Kind::PlainDate | Kind::PlainMonthDay | Kind::PlainDateTime => to_date(&fields),
        Kind::ZonedDateTime => Ok(to_zoned(&fields)?.to_plain_date()),
        _ => type_error("Not a Temporal object with a date"),
    }
}

/// A time, or undefined (one NaN operand) for none.
fn optional_time(args: &mut Args) -> Result<Option<PlainTime>> {
    match args.kind() {
        None => Ok(None),
        Some(Kind::PlainTime) => {
            let fields = args.fields(Kind::PlainTime);
            Ok(Some(to_time(&fields)?))
        }
        Some(_) => type_error("Expected a Temporal.PlainTime"),
    }
}

/// year, month, monthCode (a text slot) and day; NaN where absent.
fn calendar_fields(args: &mut Args) -> Result<CalendarFields> {
    let mut fields = CalendarFields::new();
    fields.year = args.optional().map(saturate_i32);
    fields.month = args.optional().map(saturate_u8);
    if args.peek_present() {
        fields.month_code = Some(MonthCode::try_from_utf8(args.text()?.as_bytes())?);
    } else {
        args.number();
    }
    fields.day = args.optional().map(saturate_u8);
    Ok(fields)
}

/// hour through nanosecond; NaN where absent. Under `reject`, a value
/// outside its type is out of range for the field.
fn partial_time(args: &mut Args, overflow: Option<f64>) -> Result<PartialTime> {
    let reject = overflow == Some(1.0);
    let mut values = [None; 6];
    for value in &mut values {
        *value = args.optional();
        if reject && value.is_some_and(|value| !(0.0..=65535.0).contains(&value)) {
            return range("Time field out of range");
        }
    }
    let byte = |value: Option<f64>| -> Result<Option<u8>> {
        match value {
            Some(value) if reject && value > 255.0 => range("Time field out of range"),
            Some(value) => Ok(Some(saturate_u8(value))),
            None => Ok(None),
        }
    };
    Ok(PartialTime {
        hour: byte(values[0])?,
        minute: byte(values[1])?,
        second: byte(values[2])?,
        millisecond: values[3].map(saturate_u16),
        microsecond: values[4].map(saturate_u16),
        nanosecond: values[5].map(saturate_u16),
    })
}

fn overflow_of(code: Option<f64>) -> Option<Overflow> {
    match code {
        Some(code) if code == 1.0 => Some(Overflow::Reject),
        Some(_) => Some(Overflow::Constrain),
        None => None,
    }
}

/// overflow: 0 constrain, 1 reject.
fn overflow(args: &mut Args) -> Option<Overflow> {
    overflow_of(args.optional())
}

/// calendarName: 0 auto, 1 always, 2 never, 3 critical.
fn display_calendar(args: &mut Args) -> Result<DisplayCalendar> {
    Ok(match args.code() {
        None | Some(0) => DisplayCalendar::Auto,
        Some(1) => DisplayCalendar::Always,
        Some(2) => DisplayCalendar::Never,
        Some(3) => DisplayCalendar::Critical,
        Some(_) => return range("Invalid calendarName"),
    })
}

/// disambiguation: 0 compatible, 1 earlier, 2 later, 3 reject.
fn disambiguation(args: &mut Args) -> Result<Disambiguation> {
    Ok(match args.code() {
        None | Some(0) => Disambiguation::Compatible,
        Some(1) => Disambiguation::Earlier,
        Some(2) => Disambiguation::Later,
        Some(3) => Disambiguation::Reject,
        Some(_) => return range("Invalid disambiguation"),
    })
}

/// The calendar fields of a date: CALENDAR_FIELD's selector.
fn calendar_field(date: &PlainDate, which: i32) -> Result<Value> {
    let number = |value: i64| Value::Number(value as f64);
    Ok(match which {
        0 => number(date.year().into()),
        1 => number(date.month().into()),
        2 => Value::Text(String::from(date.month_code().as_str())),
        3 => number(date.day().into()),
        4 => number(date.day_of_week().into()),
        5 => number(date.day_of_year().into()),
        6 => date.week_of_year().map_or(Value::Undefined, |week| number(week.into())),
        7 => date.year_of_week().map_or(Value::Undefined, |year| number(year.into())),
        8 => number(date.days_in_week().into()),
        9 => number(date.days_in_month().into()),
        10 => number(date.days_in_year().into()),
        11 => number(date.months_in_year().into()),
        12 => Value::Boolean(date.in_leap_year()),
        13 => date.era().map_or(Value::Undefined, |era| Value::Text(String::from(era.as_str()))),
        14 => date.era_year().map_or(Value::Undefined, |year| number(year.into())),
        _ => return type_error("Unknown calendar field"),
    })
}

/// Duration.prototype.total of a duration without calendar units in a unit
/// of at most a day, without relativeTo: the exact quotient of its
/// nanoseconds, correctly rounded to a Number as the specification requires
/// (temporal_rs divides in floating point). None where that does not apply.
fn exact_total(duration: &Duration, unit: Unit) -> Option<f64> {
    if duration.years() != 0 || duration.months() != 0 || duration.weeks() != 0 {
        return None;
    }
    let divisor: i128 = match unit {
        Unit::Nanosecond => 1,
        Unit::Microsecond => 1_000,
        Unit::Millisecond => 1_000_000,
        Unit::Second => 1_000_000_000,
        Unit::Minute => 60_000_000_000,
        Unit::Hour => 3_600_000_000_000,
        Unit::Day => 86_400_000_000_000,
        _ => return None,
    };
    let total = i128::from(duration.days()) * 86_400_000_000_000
        + i128::from(duration.hours()) * 3_600_000_000_000
        + i128::from(duration.minutes()) * 60_000_000_000
        + i128::from(duration.seconds()) * 1_000_000_000
        + i128::from(duration.milliseconds()) * 1_000_000
        + duration.microseconds().checked_mul(1_000)?
        + duration.nanoseconds();
    Some(quotient(total, divisor))
}

/// `numerator / divisor` correctly rounded (to nearest, ties to even), in
/// integer arithmetic: the quotient scaled to at least 54 significant bits,
/// then rounded to 53 using the discarded bits and the remainder.
fn quotient(numerator: i128, divisor: i128) -> f64 {
    let negative = numerator < 0;
    let n = numerator.unsigned_abs();
    let d = divisor.unsigned_abs();
    if n == 0 || d == 0 {
        return 0.0;
    }
    let bits = |x: u128| 128 - x.leading_zeros() as i32;
    // n < 2^84 and d < 2^47 here, so the shifted numerator stays below 2^102.
    let k = (54 + bits(d) - bits(n)).max(0);
    let scaled = n << k;
    let q = scaled / d;
    let r = scaled % d;
    let s = (bits(q) - 53).max(0);
    let mut m = q >> s;
    let round_up = if s == 0 {
        2 * r > d || (2 * r == d && m & 1 == 1)
    } else {
        let low = q & ((1u128 << s) - 1);
        let half = 1u128 << (s - 1);
        low > half || (low == half && (r != 0 || m & 1 == 1))
    };
    if round_up {
        m += 1;
    }
    // A power of two in the normal range: exact scaling.
    let scale = f64::from_bits(((1023 + i64::from(s - k)) as u64) << 52);
    let value = (m as f64) * scale;
    if negative { -value } else { value }
}

/// SystemTimeZoneIdentifier: the host's zone, or UTC.
fn system_zone() -> TimeZone {
    let name = crate::zones::system_time_zone();
    if name.is_empty() {
        return TimeZone::utc_with_provider(&HostZones);
    }
    TimeZone::try_from_identifier_str_with_provider(&name, &HostZones)
        .unwrap_or_else(|_| TimeZone::utc_with_provider(&HostZones))
}

/// offset: 0 use, 1 prefer, 2 ignore, 3 reject; undefined for the default.
fn offset_option(args: &mut Args) -> Result<Option<OffsetDisambiguation>> {
    Ok(match args.code() {
        None => None,
        Some(0) => Some(OffsetDisambiguation::Use),
        Some(1) => Some(OffsetDisambiguation::Prefer),
        Some(2) => Some(OffsetDisambiguation::Ignore),
        Some(3) => Some(OffsetDisambiguation::Reject),
        Some(_) => return range("Invalid offset option"),
    })
}

/// An offset string (a text slot), or undefined.
fn optional_offset(args: &mut Args) -> Result<Option<UtcOffset>> {
    if args.peek_present() {
        Ok(Some(UtcOffset::from_utf8(args.text()?.as_bytes())?))
    } else {
        args.number();
        Ok(None)
    }
}

/// year, month and monthCode of a year-month; NaN where absent.
fn year_month_fields(args: &mut Args) -> Result<YearMonthCalendarFields> {
    let mut fields = YearMonthCalendarFields::new();
    fields.year = args.optional().map(saturate_i32);
    fields.month = args.optional().map(saturate_u8);
    if args.peek_present() {
        fields.month_code = Some(MonthCode::try_from_utf8(args.text()?.as_bytes())?);
    } else {
        args.number();
    }
    Ok(fields)
}

pub fn to_year_month(fields: &[f64; 10]) -> Result<PlainYearMonth> {
    Ok(PlainYearMonth::try_new_iso(saturate_i32(fields[0]), saturate_u8(fields[1]), Some(saturate_u8(fields[2])))?)
}

pub fn year_month(value: &PlainYearMonth) -> Result<Value> {
    require_iso(value.calendar())?;
    let mut fields = [0.0; 10];
    fields[..4].copy_from_slice(&[
        f64::from(value.year()),
        f64::from(value.month()),
        f64::from(value.reference_day()),
        0.0,
    ]);
    Ok(Value::Object(Kind::PlainYearMonth, fields))
}

pub fn to_month_day(fields: &[f64; 10]) -> Result<PlainMonthDay> {
    Ok(PlainMonthDay::new_with_overflow(
        saturate_u8(fields[1]),
        saturate_u8(fields[2]),
        Calendar::ISO,
        Overflow::Reject,
        Some(saturate_i32(fields[0])),
    )?)
}

pub fn month_day(value: &PlainMonthDay) -> Result<Value> {
    require_iso(value.calendar())?;
    let mut fields = [0.0; 10];
    fields[..4].copy_from_slice(&[
        f64::from(value.reference_year()),
        f64::from(value.month_code().to_month_integer()),
        f64::from(value.day()),
        0.0,
    ]);
    Ok(Value::Object(Kind::PlainMonthDay, fields))
}

/// The calendar fields of a year-month (CALENDAR_FIELD's selectors).
fn year_month_field(value: &PlainYearMonth, which: i32) -> Result<Value> {
    let number = |value: i64| Value::Number(value as f64);
    Ok(match which {
        0 => number(value.year().into()),
        1 => number(value.month().into()),
        2 => Value::Text(String::from(value.month_code().as_str())),
        9 => number(value.days_in_month().into()),
        10 => number(value.days_in_year().into()),
        11 => number(value.months_in_year().into()),
        12 => Value::Boolean(value.in_leap_year()),
        13 => value.era().map_or(Value::Undefined, |era| Value::Text(String::from(era.as_str()))),
        14 => value.era_year().map_or(Value::Undefined, |year| number(year.into())),
        _ => return type_error("Unknown year-month field"),
    })
}

/// The time and zone fields of a ZonedDateTime: hour (0) to nanosecond
/// (5), offsetNanoseconds (6), offset (7), hoursInDay (8), timeZoneId (9).
fn zoned_field(value: &ZonedDateTime, which: i32) -> Result<Value> {
    let number = |value: i64| Value::Number(value as f64);
    Ok(match which {
        0 => number(value.hour().into()),
        1 => number(value.minute().into()),
        2 => number(value.second().into()),
        3 => number(value.millisecond().into()),
        4 => number(value.microsecond().into()),
        5 => number(value.nanosecond().into()),
        6 => number(value.offset_nanoseconds()),
        7 => Value::Text(value.offset()),
        8 => Value::Number(value.hours_in_day_with_provider(&HostZones)?),
        9 => Value::Text(value.time_zone().identifier_with_provider(&HostZones)?),
        _ => return type_error("Unknown ZonedDateTime field"),
    })
}

pub fn to_zoned(fields: &[f64; 10]) -> Result<ZonedDateTime> {
    let nanoseconds = to_instant(fields)?.as_i128();
    let zone = zone_from_fields(fields[2], fields[3], fields[4])?;
    Ok(ZonedDateTime::try_new_with_provider(nanoseconds, zone, Calendar::ISO, &HostZones)?)
}

pub fn zoned(value: &ZonedDateTime) -> Result<Value> {
    require_iso(value.calendar())?;
    let (ms, ns) = epoch_parts(value.epoch_nanoseconds().as_i128());
    let (kind, a, b) = zone_fields(value.time_zone());
    let mut fields = [0.0; 10];
    fields[..6].copy_from_slice(&[ms, ns, kind, a, b, 0.0]);
    Ok(Value::Object(Kind::ZonedDateTime, fields))
}

// ==== Options ====

/// A unit code: undefined, 0 for auto, then nanosecond (1) to year (10).
pub fn unit(args: &mut Args) -> Result<Option<Unit>> {
    Ok(match args.code() {
        None => None,
        Some(code) => Some(match code {
            0 => Unit::Auto,
            1 => Unit::Nanosecond,
            2 => Unit::Microsecond,
            3 => Unit::Millisecond,
            4 => Unit::Second,
            5 => Unit::Minute,
            6 => Unit::Hour,
            7 => Unit::Day,
            8 => Unit::Week,
            9 => Unit::Month,
            10 => Unit::Year,
            _ => return range("Invalid unit"),
        }),
    })
}

/// A rounding mode code, in the order of the specification's table.
pub fn rounding_mode(args: &mut Args) -> Result<Option<RoundingMode>> {
    Ok(match args.code() {
        None => None,
        Some(code) => Some(match code {
            0 => RoundingMode::Ceil,
            1 => RoundingMode::Floor,
            2 => RoundingMode::Expand,
            3 => RoundingMode::Trunc,
            4 => RoundingMode::HalfCeil,
            5 => RoundingMode::HalfFloor,
            6 => RoundingMode::HalfExpand,
            7 => RoundingMode::HalfTrunc,
            8 => RoundingMode::HalfEven,
            _ => return range("Invalid rounding mode"),
        }),
    })
}

/// A rounding increment that GetRoundingIncrementOption already checked to
/// be an integer from 1 to 10^9.
pub fn increment(args: &mut Args) -> Result<Option<RoundingIncrement>> {
    match args.optional() {
        None => Ok(None),
        Some(value) => Ok(Some(RoundingIncrement::try_new(value as u32)?)),
    }
}

/// largestUnit, smallestUnit, roundingMode and roundingIncrement.
pub fn difference_settings(args: &mut Args) -> Result<DifferenceSettings> {
    let mut settings = DifferenceSettings::default();
    settings.largest_unit = unit(args)?;
    settings.smallest_unit = unit(args)?;
    settings.rounding_mode = rounding_mode(args)?;
    settings.increment = increment(args)?;
    Ok(settings)
}

/// fractionalSecondDigits (-1 for auto, else 0 to 9), smallestUnit and
/// roundingMode.
pub fn to_string_options(args: &mut Args) -> Result<ToStringRoundingOptions> {
    let precision = match args.code() {
        None | Some(-1) => Precision::Auto,
        Some(digits @ 0..=9) => Precision::Digit(digits as u8),
        Some(_) => return range("Invalid fractionalSecondDigits"),
    };
    let smallest_unit = unit(args)?;
    let rounding_mode = rounding_mode(args)?;
    Ok(ToStringRoundingOptions { precision, smallest_unit, rounding_mode })
}

/// A PlainDate or ZonedDateTime operand, or undefined.
pub fn relative_to(args: &mut Args) -> Result<Option<RelativeTo>> {
    match args.kind() {
        None => Ok(None),
        Some(Kind::PlainDate) => {
            let fields = args.fields(Kind::PlainDate);
            Ok(Some(RelativeTo::PlainDate(to_date(&fields)?)))
        }
        Some(Kind::ZonedDateTime) => {
            let fields = args.fields(Kind::ZonedDateTime);
            Ok(Some(RelativeTo::ZonedDateTime(to_zoned(&fields)?)))
        }
        Some(_) => type_error("Invalid relativeTo"),
    }
}

