//! Intl.RelativeTimeFormat's patterns (ECMA-402 17) from ICU4X's relative
//! time data. The JavaScript layer formats the number with its own
//! NumberFormat, as the specification does, and puts it in the pattern.
//!
//! | index | operand |
//! | --- | --- |
//! | 0 | data locale |
//! | 1 | unit: 0 second, 1 minute, 2 hour, 3 day, 4 week, 5 month, 6 quarter, 7 year |
//! | 2 | style: 0 long, 1 short, 2 narrow |
//! | 3 | the value to look up among the named relative times (`numeric: "auto"`), or undefined |
//! | 4 | tense: 0 future, 1 past |
//! | 5 | the absolute value, as a decimal string |
//!
//! The output is `r` and the named relative time ("yesterday") when operand
//! 3 has one, otherwise `p` and the pattern with U+001F for the number.

use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result, Value};
use alloc::string::String;
use alloc::vec::Vec;
use fixed_decimal::{Decimal, SignedRoundingMode, UnsignedRoundingMode};
use icu_experimental::relativetime::provider::*;
use icu_locale_core::Locale;
use icu_plurals::{PluralOperands, PluralRules, PluralRulesPreferences};
use icu_provider::buf::AsDeserializingBufferProvider;
use icu_provider::marker::ErasedMarker;
use icu_provider::prelude::*;
use writeable::Writeable;

pub(crate) const RELATIVE_PATTERN: u32 = 500;

pub(crate) fn call(op: u32, args: &Args) -> Result<Value> {
    match op {
        RELATIVE_PATTERN => pattern(args).map(Value::Text),
        _ => Err(Error::Type("unknown RelativeTimeFormat operation")),
    }
}

const DATA: Error = Error::Range("Intl relative time data is missing for this locale");

type Patterns = DataPayload<ErasedMarker<RelativeTimePatternData<'static>>>;

struct Entry {
    locale: Vec<u16>,
    field: [i32; 2],
    patterns: Patterns,
    plurals: PluralRules,
}

/// Patterns and plural rules by locale, unit and style, most recently used
/// last.
static ENTRIES: Global<Vec<Entry>> = Global::new(Vec::new());
const CAPACITY: usize = 4;

fn load(locale: &Locale, unit: i32, style: i32) -> Result<Patterns> {
    let data_locale = DataLocale::from(locale);
    let request = DataRequest { id: DataIdentifierBorrowed::for_locale(&data_locale), ..Default::default() };
    let provider = HostProvider.as_deserializing();
    macro_rules! load {
        ($marker:ty) => {
            DataProvider::<$marker>::load(&provider, request).map(|response| response.payload.cast())
        };
    }
    match (unit, style) {
        (0, 0) => load!(LongSecondRelativeV1),
        (0, 1) => load!(ShortSecondRelativeV1),
        (0, _) => load!(NarrowSecondRelativeV1),
        (1, 0) => load!(LongMinuteRelativeV1),
        (1, 1) => load!(ShortMinuteRelativeV1),
        (1, _) => load!(NarrowMinuteRelativeV1),
        (2, 0) => load!(LongHourRelativeV1),
        (2, 1) => load!(ShortHourRelativeV1),
        (2, _) => load!(NarrowHourRelativeV1),
        (3, 0) => load!(LongDayRelativeV1),
        (3, 1) => load!(ShortDayRelativeV1),
        (3, _) => load!(NarrowDayRelativeV1),
        (4, 0) => load!(LongWeekRelativeV1),
        (4, 1) => load!(ShortWeekRelativeV1),
        (4, _) => load!(NarrowWeekRelativeV1),
        (5, 0) => load!(LongMonthRelativeV1),
        (5, 1) => load!(ShortMonthRelativeV1),
        (5, _) => load!(NarrowMonthRelativeV1),
        (6, 0) => load!(LongQuarterRelativeV1),
        (6, 1) => load!(ShortQuarterRelativeV1),
        (6, _) => load!(NarrowQuarterRelativeV1),
        (_, 0) => load!(LongYearRelativeV1),
        (_, 1) => load!(ShortYearRelativeV1),
        _ => load!(NarrowYearRelativeV1),
    }
    .map_err(|_| DATA)
}

fn entry(args: &Args) -> Result<&'static Entry> {
    let locale = args.units(0);
    let field = [args.int(1, 0), args.int(2, 0)];
    let cache = ENTRIES.get();
    match cache.iter().rposition(|entry| entry.field == field && entry.locale == locale) {
        Some(index) if index + 1 == cache.len() => {}
        Some(index) => {
            let entry = cache.remove(index);
            cache.push(entry);
        }
        None => {
            let tag = Locale::try_from_str(&args.string(0)).map_err(|_| Error::Range("invalid locale"))?;
            let patterns = load(&tag, field[0], field[1])?;
            let plurals = PluralRules::try_new_cardinal_unstable(
                &HostProvider.as_deserializing(),
                PluralRulesPreferences::from(&tag),
            )
            .map_err(|_| DATA)?;
            if cache.len() == CAPACITY {
                cache.remove(0);
            }
            cache.push(Entry { locale: locale.to_vec(), field, patterns, plurals });
        }
    }
    Ok(&cache[cache.len() - 1])
}

fn pattern(args: &Args) -> Result<String> {
    let entry = entry(args)?;
    let data = entry.patterns.get();
    let named = args.number(3);
    if !named.is_nan() && (-128.0..=127.0).contains(&named) {
        if let Some(text) = data.relatives.get(&(named as i8)) {
            let mut output = String::from("r");
            output.push_str(text);
            return Ok(output);
        }
    }
    // The plural category of the number as the default NumberFormat and
    // PluralRules round it: at most 3 fraction digits, half expand.
    let text: String = args.string(5).chars().filter(|&c| c != '+').collect();
    let mut value = Decimal::try_from_str(&text).map_err(|_| Error::Range("invalid value"))?;
    value.round_with_mode(-3, SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand));
    value.absolute.trim_end();
    let patterns = if args.int(4, 0) == 1 { &data.past } else { &data.future };
    let pattern = patterns.get(PluralOperands::from(&value), &entry.plurals);
    let mut output = String::from("p");
    let _ = pattern.interpolate(("\u{1f}",)).write_to(&mut output);
    Ok(output)
}
