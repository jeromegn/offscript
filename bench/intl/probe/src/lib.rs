//! Intl measurement probe (docs/intl.md).
//!
//! Each Cargo feature adds one exported entry point that exercises an ICU4X
//! component the way an ECMA-402 built-in would, so that LTO keeps exactly the
//! code a runtime would need for it. With the `baked` feature the component
//! links ICU4X compiled data; with `buffer` it links no locale data and loads
//! postcard payloads from the host through two imports (`provider.rs`).
//!
//! Strings cross as UTF-8 (UTF-16 for the segmenter) in a reserved input
//! buffer; results are written to an output buffer. Every entry point returns
//! the output length or a negative error code.

#![no_std]
// The three manifests (docs/intl.md) each declare only their own features.
#![allow(unexpected_cfgs)]
// Each configuration compiles a different subset of the helpers below.
#![allow(dead_code, unused_imports, unused_macros)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use icu_locale_core::Locale;
use writeable::Writeable;

#[cfg(all(feature = "baked", feature = "buffer"))]
compile_error!("choose one data mode: `baked` or `buffer`");

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

#[cfg(feature = "buffer")]
pub mod provider;

/// Single-threaded global state (wasm32 without atomics).
pub(crate) struct Global<T>(pub(crate) UnsafeCell<T>);
// SAFETY: wasm32-unknown-unknown without the atomics feature is single-threaded,
// and no export re-enters another.
unsafe impl<T> Sync for Global<T> {}

static INPUT: Global<Vec<u8>> = Global(UnsafeCell::new(Vec::new()));
static OUTPUT: Global<String> = Global(UnsafeCell::new(String::new()));

fn input() -> &'static [u8] {
    // SAFETY: see Global.
    unsafe { &*INPUT.0.get() }
}

/// The output buffer, emptied for a new result.
fn output() -> &'static mut String {
    // SAFETY: see Global.
    let out = unsafe { &mut *OUTPUT.0.get() };
    out.clear();
    out
}

fn output_len() -> usize {
    // SAFETY: see Global.
    unsafe { (&*OUTPUT.0.get()).len() }
}

const ERR_LOCALE: i32 = -1;
const ERR_DATA: i32 = -2;
const ERR_INPUT: i32 = -3;

/// Reserve `len` input bytes and return their address.
#[unsafe(no_mangle)]
pub extern "C" fn intl_input(len: usize) -> *mut u8 {
    // SAFETY: see Global.
    let buffer = unsafe { &mut *INPUT.0.get() };
    buffer.clear();
    buffer.resize(len, 0);
    buffer.as_mut_ptr()
}

/// Address of the last result.
#[unsafe(no_mangle)]
pub extern "C" fn intl_output() -> *const u8 {
    // SAFETY: see Global.
    unsafe { (&*OUTPUT.0.get()).as_ptr() }
}

fn split(first: usize, total: usize) -> Option<(&'static [u8], &'static [u8])> {
    let bytes = input().get(..total)?;
    (first <= total).then(|| bytes.split_at(first))
}

fn locale(bytes: &[u8]) -> Result<Locale, i32> {
    Locale::try_from_utf8(bytes).map_err(|_| ERR_LOCALE)
}

fn finish(result: Result<(), i32>) -> i32 {
    match result {
        Ok(()) => output_len() as i32,
        Err(code) => code,
    }
}

fn written(result: Result<usize, i32>) -> i32 {
    match result {
        Ok(len) => len as i32,
        Err(code) => code,
    }
}

/// Call the compiled-data constructor or its `_with_buffer_provider` twin.
macro_rules! construct {
    ($path:path, $baked:ident, $buffer:ident $(, $arg:expr)*) => {{
        #[cfg(feature = "buffer")]
        let value = <$path>::$buffer(&crate::provider::HostProvider $(, $arg)*);
        #[cfg(not(feature = "buffer"))]
        let value = <$path>::$baked($($arg),*);
        value
    }};
}

/// DateTimeFormatter's `_with_buffer_provider` constructors wrap the provider
/// in a compatibility layer that converts 2.0-era time zone data at run time
/// (29 KB of code for `timeZoneName`). With `unstable_ctors` the probe calls the
/// version-pinned `_unstable` constructors over `as_deserializing()` instead.
macro_rules! construct_datetime {
    ($path:path $(, $arg:expr)*) => {{
        #[cfg(all(feature = "buffer", feature = "unstable_ctors"))]
        let value = {
            use icu_provider::buf::AsDeserializingBufferProvider;
            <$path>::try_new_unstable(&crate::provider::HostProvider.as_deserializing() $(, $arg)*)
        };
        #[cfg(all(feature = "buffer", not(feature = "unstable_ctors")))]
        let value = <$path>::try_new_with_buffer_provider(&crate::provider::HostProvider $(, $arg)*);
        #[cfg(not(feature = "buffer"))]
        let value = <$path>::try_new($($arg),*);
        value
    }};
}

#[allow(unused_imports)]
pub(crate) use {construct, construct_datetime};

/// `base`: parse a BCP-47 tag and write it back in canonical syntax
/// (`Intl.getCanonicalLocales` without alias data).
#[unsafe(no_mangle)]
pub extern "C" fn intl_locale_syntax(len: usize) -> i32 {
    written((|| {
        let locale = locale(input().get(..len).ok_or(ERR_INPUT)?)?;
        let out = output();
        let _ = locale.write_to(out);
        Ok(out.len())
    })())
}

#[cfg(feature = "decimal")]
mod decimal {
    use super::*;
    use fixed_decimal::Decimal;
    use icu_decimal::{DecimalFormatter, DecimalFormatterPreferences};

    pub(crate) fn formatter(locale: &Locale) -> Result<DecimalFormatter, i32> {
        let prefs = DecimalFormatterPreferences::from(locale);
        construct!(DecimalFormatter, try_new, try_new_with_buffer_provider, prefs, Default::default())
            .map_err(|_| ERR_DATA)
    }

    pub(crate) fn format(formatter: &DecimalFormatter, digits: &[u8]) -> Result<(), i32> {
        let value = Decimal::try_from_utf8(digits).map_err(|_| ERR_INPUT)?;
        let _ = formatter.format(&value).write_to(output());
        Ok(())
    }

    /// `Number.prototype.toLocaleString(locale)` without options: input is
    /// the locale followed by the number's decimal digits.
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_decimal(locale_len: usize, total: usize) -> i32 {
        finish((|| {
            let (tag, digits) = split(locale_len, total).ok_or(ERR_INPUT)?;
            format(&formatter(&locale(tag)?)?, digits)
        })())
    }
}

#[cfg(feature = "plurals")]
mod plurals {
    use super::*;
    use fixed_decimal::Decimal;
    use icu_plurals::{PluralRules, PluralRulesPreferences};

    /// `Intl.PluralRules.prototype.select`: returns the category index.
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_plural(locale_len: usize, total: usize, ordinal: u32) -> i32 {
        written((|| {
            let (tag, digits) = split(locale_len, total).ok_or(ERR_INPUT)?;
            let prefs = PluralRulesPreferences::from(&locale(tag)?);
            let rules = if ordinal != 0 {
                construct!(PluralRules, try_new_ordinal, try_new_ordinal_with_buffer_provider, prefs)
            } else {
                construct!(PluralRules, try_new_cardinal, try_new_cardinal_with_buffer_provider, prefs)
            }
            .map_err(|_| ERR_DATA)?;
            let value = Decimal::try_from_utf8(digits).map_err(|_| ERR_INPUT)?;
            Ok(rules.category_for(&value) as usize)
        })())
    }
}

#[cfg(feature = "datetime")]
mod datetime {
    use super::*;
    use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder};
    use icu_datetime::input::{Date, DateTime, Time};
    use icu_datetime::options::{Length, TimePrecision};
    use icu_datetime::{DateTimeFormatter, DateTimeFormatterPreferences};

    /// `Intl.DateTimeFormat(locale, options).format(date)`: the field set is
    /// chosen at run time and the calendar comes from the locale (`-u-ca-`).
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_datetime(
        locale_len: usize,
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        options: u32,
    ) -> i32 {
        finish((|| {
            let tag = input().get(..locale_len).ok_or(ERR_INPUT)?;
            let prefs = DateTimeFormatterPreferences::from(&locale(tag)?);
            let mut builder = FieldSetBuilder::new();
            builder.length = Some(match options & 3 {
                0 => Length::Long,
                1 => Length::Medium,
                _ => Length::Short,
            });
            builder.date_fields = Some(match (options >> 2) & 3 {
                0 => DateFields::YMD,
                1 => DateFields::YMDE,
                2 => DateFields::YM,
                _ => DateFields::MD,
            });
            if options & 16 != 0 {
                builder.time_precision = Some(TimePrecision::Minute);
            }
            let field_set = builder.build_composite_datetime().map_err(|_| ERR_INPUT)?;
            let formatter = construct_datetime!(DateTimeFormatter<_>, prefs, field_set)
            .map_err(|_| ERR_DATA)?;
            let value = DateTime {
                date: Date::try_new_iso(year, month as u8, day as u8).map_err(|_| ERR_INPUT)?,
                time: Time::try_new(hour as u8, minute as u8, 0, 0).map_err(|_| ERR_INPUT)?,
            };
            let _ = formatter.format(&value).write_to(output());
            Ok(())
        })())
    }
}

#[cfg(feature = "datetime_gregorian")]
mod datetime_gregorian {
    use super::*;
    use icu_calendar::Gregorian;
    use icu_datetime::fieldsets::YMD;
    use icu_datetime::input::Date;
    use icu_datetime::{DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter};

    /// Gregorian year-month-day (medium) with the field set fixed at compile time.
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_date_gregorian(locale_len: usize, year: i32, month: u32, day: u32) -> i32 {
        finish((|| {
            let tag = input().get(..locale_len).ok_or(ERR_INPUT)?;
            let prefs = DateTimeFormatterPreferences::from(&locale(tag)?);
            let formatter =
                construct_datetime!(FixedCalendarDateTimeFormatter<Gregorian, YMD>, prefs, YMD::medium())
            .map_err(|_| ERR_DATA)?;
            let date = Date::try_new_gregorian(year, month as u8, day as u8).map_err(|_| ERR_INPUT)?;
            let _ = formatter.format(&date).write_to(output());
            Ok(())
        })())
    }
}

#[cfg(feature = "datetime_zoned")]
mod datetime_zoned {
    use super::*;
    use icu_datetime::fieldsets::builder::{DateFields, FieldSetBuilder, ZoneStyle};
    use icu_datetime::input::{Date, Time};
    use icu_datetime::options::{Length, TimePrecision};
    use icu_datetime::{DateTimeFormatter, DateTimeFormatterPreferences};
    use icu_time::zone::{IanaParser, UtcOffset, ZoneNameTimestamp};
    use icu_time::ZonedDateTime;

    /// DateTimeFormat with `timeZoneName`: the input is the locale followed by
    /// an IANA time zone id; the UTC offset comes from the host's tzdb.
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_datetime_zoned(
        locale_len: usize,
        total: usize,
        year: i32,
        month: u32,
        day: u32,
        offset_seconds: i32,
        style: u32,
    ) -> i32 {
        finish((|| {
            let (tag, zone) = split(locale_len, total).ok_or(ERR_INPUT)?;
            let prefs = DateTimeFormatterPreferences::from(&locale(tag)?);
            let mut builder = FieldSetBuilder::new();
            builder.length = Some(Length::Medium);
            builder.date_fields = Some(DateFields::YMD);
            builder.time_precision = Some(TimePrecision::Minute);
            builder.zone_style = Some(match style {
                0 => ZoneStyle::SpecificLong,
                1 => ZoneStyle::SpecificShort,
                2 => ZoneStyle::GenericLong,
                3 => ZoneStyle::GenericShort,
                4 => ZoneStyle::Location,
                _ => ZoneStyle::LocalizedOffsetLong,
            });
            let field_set = builder.build_composite().map_err(|_| ERR_INPUT)?;
            let formatter = construct_datetime!(DateTimeFormatter<_>, prefs, field_set)
            .map_err(|_| ERR_DATA)?;
            let parser = construct!(IanaParser, new, try_new_with_buffer_provider);
            #[cfg(feature = "buffer")]
            let parser = parser.map_err(|_| ERR_DATA)?;
            #[cfg(feature = "buffer")]
            let parser = parser.as_borrowed();
            let zone = parser.parse(core::str::from_utf8(zone).map_err(|_| ERR_INPUT)?);
            let date = Date::try_new_iso(year, month as u8, day as u8).map_err(|_| ERR_INPUT)?;
            let time = Time::try_new(12, 0, 0, 0).map_err(|_| ERR_INPUT)?;
            let offset = UtcOffset::try_from_seconds(offset_seconds).map_err(|_| ERR_INPUT)?;
            let value = ZonedDateTime {
                date,
                time,
                zone: zone
                    .with_offset(Some(offset))
                    .with_zone_name_timestamp(ZoneNameTimestamp::from_zoned_date_time(
                        ZonedDateTime { date, time, zone: offset },
                    )),
            };
            let _ = formatter.format(&value).write_to(output());
            Ok(())
        })())
    }
}

#[cfg(any(
    feature = "segmenter_grapheme",
    feature = "segmenter_word",
    feature = "segmenter_word_auto",
    feature = "segmenter_sentence"
))]
mod segmenter {
    use super::*;

    /// UTF-16 code units of the input (a JavaScript string).
    fn units(len: usize) -> Result<Vec<u16>, i32> {
        let bytes = input().get(..len * 2).ok_or(ERR_INPUT)?;
        Ok(bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect())
    }

    /// `Intl.Segmenter(locale, {granularity: "grapheme"})`: number of segments.
    #[cfg(feature = "segmenter_grapheme")]
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_segment_grapheme(units_len: usize) -> i32 {
        use icu_segmenter::GraphemeClusterSegmenter;
        written((|| {
            let text = units(units_len)?;
            let segmenter = construct!(GraphemeClusterSegmenter, new, try_new_with_buffer_provider);
            #[cfg(feature = "buffer")]
            let segmenter = segmenter.map_err(|_| ERR_DATA)?;
            #[cfg(feature = "buffer")]
            let segmenter = segmenter.as_borrowed();
            Ok(segmenter.segment_utf16(&text).count().saturating_sub(1))
        })())
    }

    /// `granularity: "word"` with dictionaries for Chinese, Japanese and the
    /// Southeast Asian scripts (or LSTM models with `segmenter_word_auto`).
    #[cfg(any(feature = "segmenter_word", feature = "segmenter_word_auto"))]
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_segment_word(units_len: usize) -> i32 {
        use icu_segmenter::WordSegmenter;
        use icu_segmenter::options::{WordBreakInvariantOptions, WordBreakOptions};
        written((|| {
            let text = units(units_len)?;
            #[cfg(feature = "segmenter_word_auto")]
            let segmenter = construct!(
                WordSegmenter,
                new_auto,
                try_new_auto_with_buffer_provider,
                buffer_or_invariant!(WordBreakOptions, WordBreakInvariantOptions)
            );
            #[cfg(not(feature = "segmenter_word_auto"))]
            let segmenter = construct!(
                WordSegmenter,
                new_dictionary,
                try_new_dictionary_with_buffer_provider,
                buffer_or_invariant!(WordBreakOptions, WordBreakInvariantOptions)
            );
            #[cfg(feature = "buffer")]
            let segmenter = segmenter.map_err(|_| ERR_DATA)?;
            #[cfg(feature = "buffer")]
            let segmenter = segmenter.as_borrowed();
            Ok(segmenter.segment_utf16(&text).count().saturating_sub(1))
        })())
    }

    /// `granularity: "sentence"`.
    #[cfg(feature = "segmenter_sentence")]
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_segment_sentence(units_len: usize) -> i32 {
        use icu_segmenter::SentenceSegmenter;
        use icu_segmenter::options::{SentenceBreakInvariantOptions, SentenceBreakOptions};
        written((|| {
            let text = units(units_len)?;
            let segmenter = construct!(
                SentenceSegmenter,
                new,
                try_new_with_buffer_provider,
                buffer_or_invariant!(SentenceBreakOptions, SentenceBreakInvariantOptions)
            );
            #[cfg(feature = "buffer")]
            let segmenter = segmenter.map_err(|_| ERR_DATA)?;
            #[cfg(feature = "buffer")]
            let segmenter = segmenter.as_borrowed();
            Ok(segmenter.segment_utf16(&text).count().saturating_sub(1))
        })())
    }

    /// The buffer constructors take locale-aware options; the compiled-data
    /// ones take the invariant options.
    macro_rules! buffer_or_invariant {
        ($buffer:ty, $invariant:ty) => {{
            #[cfg(feature = "buffer")]
            let options = <$buffer>::default();
            #[cfg(not(feature = "buffer"))]
            let options = <$invariant>::default();
            options
        }};
    }
    use buffer_or_invariant;
}

#[cfg(feature = "locale")]
mod locale_component {
    use super::*;
    use icu_locale::{LocaleCanonicalizer, LocaleExpander};

    /// `Intl.getCanonicalLocales` with alias data, then `Intl.Locale.prototype.maximize`.
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_locale_canonicalize(len: usize, maximize: u32) -> i32 {
        written((|| {
            let mut locale = locale(input().get(..len).ok_or(ERR_INPUT)?)?;
            #[cfg(feature = "buffer")]
            {
                let canonicalizer = LocaleCanonicalizer::try_new_extended_with_buffer_provider(
                    &crate::provider::HostProvider,
                )
                .map_err(|_| ERR_DATA)?;
                canonicalizer.canonicalize(&mut locale);
                if maximize != 0 {
                    let expander = LocaleExpander::try_new_extended_with_buffer_provider(
                        &crate::provider::HostProvider,
                    )
                    .map_err(|_| ERR_DATA)?;
                    expander.maximize(&mut locale.id);
                }
            }
            #[cfg(not(feature = "buffer"))]
            {
                LocaleCanonicalizer::new_extended().canonicalize(&mut locale);
                if maximize != 0 {
                    LocaleExpander::new_extended().maximize(&mut locale.id);
                }
            }
            let out = output();
            let _ = locale.write_to(out);
            Ok(out.len())
        })())
    }
}

#[cfg(feature = "calendar")]
mod calendar {
    use super::*;
    use icu_calendar::{AnyCalendar, AnyCalendarKind, Date};

    /// Temporal with a non-ISO calendar: convert an ISO date and return the
    /// calendar's (year * 10000 + ordinal month * 100 + day).
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_calendar_convert(kind: u32, year: i32, month: u32, day: u32) -> i64 {
        let kind = match kind {
            0 => AnyCalendarKind::Buddhist,
            1 => AnyCalendarKind::Chinese,
            2 => AnyCalendarKind::Coptic,
            3 => AnyCalendarKind::Dangi,
            4 => AnyCalendarKind::Ethiopian,
            5 => AnyCalendarKind::EthiopianAmeteAlem,
            6 => AnyCalendarKind::Gregorian,
            7 => AnyCalendarKind::Hebrew,
            8 => AnyCalendarKind::Indian,
            9 => AnyCalendarKind::HijriTabularTypeIIFriday,
            10 => AnyCalendarKind::HijriUmmAlQura,
            11 => AnyCalendarKind::Japanese,
            12 => AnyCalendarKind::Persian,
            13 => AnyCalendarKind::Roc,
            _ => AnyCalendarKind::Iso,
        };
        #[cfg(feature = "buffer")]
        let calendar = match AnyCalendar::try_new_with_buffer_provider(&crate::provider::HostProvider, kind) {
            Ok(calendar) => calendar,
            Err(_) => return ERR_DATA as i64,
        };
        #[cfg(not(feature = "buffer"))]
        let calendar = AnyCalendar::new(kind);
        let Ok(iso) = Date::try_new_iso(year, month as u8, day as u8) else {
            return ERR_INPUT as i64;
        };
        let date = iso.to_calendar(calendar);
        let year = date.year().extended_year() as i64;
        year * 10000 + date.month().ordinal as i64 * 100 + date.day_of_month().0 as i64
    }
}

#[cfg(feature = "time")]
mod time {
    use super::*;
    use icu_time::zone::iana::IanaParserExtended;

    /// Canonicalize an IANA time zone id (Temporal and `timeZone` options).
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_time_zone_canonical(len: usize) -> i32 {
        written((|| {
            let id = core::str::from_utf8(input().get(..len).ok_or(ERR_INPUT)?).map_err(|_| ERR_INPUT)?;
            #[cfg(feature = "buffer")]
            let parser = IanaParserExtended::try_new_with_buffer_provider(&crate::provider::HostProvider)
                .map_err(|_| ERR_DATA)?;
            #[cfg(feature = "buffer")]
            let parser = parser.as_borrowed();
            #[cfg(not(feature = "buffer"))]
            let parser = IanaParserExtended::new();
            let parsed = parser.parse(id);
            let out = output();
            out.push_str(parsed.canonical);
            out.push(' ');
            out.push_str(parsed.time_zone.as_str());
            Ok(out.len())
        })())
    }
}

#[cfg(feature = "normalizer")]
mod normalizer {
    use super::*;
    use icu_normalizer::ComposingNormalizerBorrowed;

    /// What src/normalizer.wasm links, so its overlap with Intl can be counted.
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_normalize_nfc(len: usize) -> i32 {
        written((|| {
            let text = core::str::from_utf8(input().get(..len).ok_or(ERR_INPUT)?).map_err(|_| ERR_INPUT)?;
            let out = output();
            let _ = ComposingNormalizerBorrowed::new_nfc().normalize_to(text, out);
            Ok(out.len())
        })())
    }
}

/// Format through a cached formatter (the runtime would key the cache by the
/// resolved locale and options, as the RegExp engine keys compiled programs).
#[cfg(feature = "decimal")]
mod decimal_cached {
    use super::*;
    use icu_decimal::DecimalFormatter;

    const CAPACITY: usize = 8;
    static CACHE: Global<Vec<(String, DecimalFormatter)>> = Global(UnsafeCell::new(Vec::new()));

    #[unsafe(no_mangle)]
    pub extern "C" fn intl_decimal_cached(locale_len: usize, total: usize) -> i32 {
        finish((|| {
            let (tag, digits) = split(locale_len, total).ok_or(ERR_INPUT)?;
            // SAFETY: see Global.
            let cache = unsafe { &mut *CACHE.0.get() };
            let index = match cache.iter().position(|(key, _)| key.as_bytes() == tag) {
                Some(index) => index,
                None => {
                    let formatter = decimal::formatter(&locale(tag)?)?;
                    if cache.len() == CAPACITY {
                        cache.remove(0);
                    }
                    cache.push((String::from_utf8_lossy(tag).into_owned(), formatter));
                    cache.len() - 1
                }
            };
            decimal::format(&cache[index].1, digits)
        })())
    }

    /// Drop every cached formatter (and, with `buffer`, every payload).
    #[unsafe(no_mangle)]
    pub extern "C" fn intl_cache_clear() {
        // SAFETY: see Global.
        unsafe { (*CACHE.0.get()).clear() };
        #[cfg(feature = "buffer")]
        crate::provider::clear();
    }
}
