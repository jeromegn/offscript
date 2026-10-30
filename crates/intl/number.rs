//! Intl.NumberFormat and Intl.PluralRules: FormatNumericToString (ECMA-402
//! 16.5.3) over `fixed_decimal`, and ICU4X's decimal, percent and plural
//! formatting.
//!
//! The operands of every operation here start with the resolved number
//! options, in this order (src/intl.js `numberOperands`):
//!
//! | index | operand |
//! | --- | --- |
//! | 0 | locale, with `-u-nu-` when a numbering system was resolved |
//! | 1 | style: 0 decimal, 1 percent, 2 currency, 3 unit |
//! | 2-6 | minimumIntegerDigits, minimum/maximumFractionDigits, minimum/maximumSignificantDigits |
//! | 7 | rounding type: 0 fractionDigits, 1 significantDigits, 2 morePrecision, 3 lessPrecision |
//! | 8 | roundingIncrement |
//! | 9 | roundingMode: ceil, floor, expand, trunc, halfCeil, halfFloor, halfExpand, halfTrunc, halfEven |
//! | 10 | trailingZeroDisplay: 0 auto, 1 stripIfInteger |
//! | 11 | notation: 0 standard, 1 scientific, 2 engineering, 3 compact |
//! | 12 | compactDisplay: 0 short, 1 long |
//! | 13 | useGrouping: 0 false, 1 always, 2 auto, 3 min2 |
//! | 14 | signDisplay: 0 auto, 1 never, 2 always, 3 exceptZero, 4 negative |
//! | 15 | the value: a decimal string, `NaN`, `Infinity` or `-Infinity` |
//!
//! Then: the range end (16) for the range formats; the type (16: 0
//! cardinal, 1 ordinal) and the range end (17) for PluralRules.

use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result, Value};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use fixed_decimal::{
    CompactDecimal, Decimal, RoundingIncrement, Sign, SignDisplay, SignedRoundingMode, UnsignedRoundingMode,
};
use icu_decimal::options::{CompactDecimalFormatterOptions, DecimalFormatterOptions, GroupingStrategy};
use icu_decimal::preferences::CompactDecimalFormatterPreferences;
use icu_decimal::{CompactDecimalFormatter, DecimalFormatter, DecimalFormatterPreferences};
use icu_experimental::dimension::percent::formatter::{PercentFormatter, PercentFormatterPreferences};
use icu_locale_core::Locale;
use icu_plurals::{PluralCategory, PluralRuleType, PluralRules, PluralRulesPreferences, PluralRulesWithRanges};
use icu_provider::buf::AsDeserializingBufferProvider;
use writeable::{Part, PartsWrite, Writeable};

pub(crate) const NF_FORMAT: u32 = 100;
pub(crate) const NF_FORMAT_PARTS: u32 = 101;
pub(crate) const NF_FORMAT_RANGE: u32 = 102;
pub(crate) const NF_FORMAT_RANGE_PARTS: u32 = 103;
pub(crate) const PR_SELECT: u32 = 110;
pub(crate) const PR_CATEGORIES: u32 = 111;
pub(crate) const PR_SELECT_RANGE: u32 = 112;

pub(crate) fn call(op: u32, args: &Args) -> Result<Value> {
    match op {
        NF_FORMAT => format(args, false).map(Value::Text),
        NF_FORMAT_PARTS => format(args, true).map(Value::Text),
        NF_FORMAT_RANGE => format_range(args, false).map(Value::Text),
        NF_FORMAT_RANGE_PARTS => format_range(args, true).map(Value::Text),
        PR_SELECT => select(args).map(Value::Text),
        PR_CATEGORIES => categories(args).map(Value::Text),
        PR_SELECT_RANGE => select_range(args).map(Value::Text),
        _ => Err(Error::Type("unknown NumberFormat operation")),
    }
}

fn locale(args: &Args) -> Result<Locale> {
    Locale::try_from_str(&args.string(0)).map_err(|_| Error::Range("invalid locale"))
}

const DATA: Error = Error::Range("Intl data is missing for this locale");

// ==== FormatNumericToString ====

pub(crate) struct Digits {
    min_int: i16,
    min_frac: i16,
    max_frac: i16,
    min_sig: i16,
    max_sig: i16,
    kind: i32,
    increment: u32,
    mode: SignedRoundingMode,
    strip_if_integer: bool,
}

impl Digits {
    pub(crate) fn read(args: &Args) -> Self {
        let mode = match args.int(9, 6) {
            0 => SignedRoundingMode::Ceil,
            1 => SignedRoundingMode::Floor,
            2 => SignedRoundingMode::Unsigned(UnsignedRoundingMode::Expand),
            3 => SignedRoundingMode::Unsigned(UnsignedRoundingMode::Trunc),
            4 => SignedRoundingMode::HalfCeil,
            5 => SignedRoundingMode::HalfFloor,
            7 => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfTrunc),
            8 => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfEven),
            _ => SignedRoundingMode::Unsigned(UnsignedRoundingMode::HalfExpand),
        };
        Digits {
            min_int: args.int(2, 1) as i16,
            min_frac: args.int(3, 0) as i16,
            max_frac: args.int(4, 3) as i16,
            min_sig: args.int(5, 1) as i16,
            max_sig: args.int(6, 21) as i16,
            kind: args.int(7, 0),
            increment: args.int(8, 1).max(1) as u32,
            mode,
            strip_if_integer: args.int(10, 0) == 1,
        }
    }
}

fn magnitude(value: &Decimal) -> i16 {
    if value.absolute.is_zero() { 0 } else { value.absolute.nonzero_magnitude_start() }
}

/// ToRawPrecision: the value and its rounding magnitude.
fn raw_precision(x: &Decimal, min: i16, max: i16, mode: SignedRoundingMode) -> (Decimal, i16) {
    let mut value = x.clone();
    let position = magnitude(&value) - max + 1;
    value.round_with_mode(position, mode);
    value.absolute.trim_end();
    let low = magnitude(&value) - min + 1;
    if low < 0 {
        value.absolute.pad_end(low);
    }
    (value, position)
}

/// The fixed_decimal form of a rounding increment of `increment` at
/// fraction digit `max_frac`: the rounding position and the multiple.
fn increment_position(increment: u32, max_frac: i16) -> (i16, RoundingIncrement) {
    // increment is k × 10^shift with k one of 1, 2, 5 and 25.
    let mut shift = 0i16;
    let mut k = increment;
    while k >= 10 && k % 10 == 0 {
        k /= 10;
        shift += 1;
    }
    let multiple = match k {
        2 => RoundingIncrement::MultiplesOf2,
        5 => RoundingIncrement::MultiplesOf5,
        25 => RoundingIncrement::MultiplesOf25,
        _ => RoundingIncrement::MultiplesOf1,
    };
    (-max_frac + shift, multiple)
}

/// ToRawFixed: the value and its rounding magnitude.
fn raw_fixed(x: &Decimal, min: i16, max: i16, increment: u32, mode: SignedRoundingMode) -> (Decimal, i16) {
    let mut value = x.clone();
    let (position, multiple) = increment_position(increment, max);
    value.round_with_mode_and_increment(position, mode, multiple);
    value.absolute.trim_end();
    if -min < 0 {
        value.absolute.pad_end(-min);
    }
    (value, -max)
}

/// FormatNumericToString's rounding, on a finite value.
pub(crate) fn round(x: &Decimal, digits: &Digits) -> Decimal {
    let mut value = match digits.kind {
        1 => raw_precision(x, digits.min_sig, digits.max_sig, digits.mode).0,
        2 | 3 => {
            let (s, s_magnitude) = raw_precision(x, digits.min_sig, digits.max_sig, digits.mode);
            let (f, f_magnitude) =
                raw_fixed(x, digits.min_frac, digits.max_frac, digits.increment, digits.mode);
            let significant_wins = (s_magnitude <= f_magnitude) == (digits.kind == 2);
            if significant_wins { s } else { f }
        }
        _ => raw_fixed(x, digits.min_frac, digits.max_frac, digits.increment, digits.mode).0,
    };
    if digits.strip_if_integer && value.absolute.nonzero_magnitude_end() >= 0 {
        value.absolute.trim_end();
    }
    if digits.min_int > 1 {
        value.absolute.pad_start(digits.min_int);
    }
    value
}

/// The value operand: a finite decimal, or `Err` with NaN (`None`) or an
/// infinity's sign.
fn value(text: &str) -> core::result::Result<Decimal, Option<Sign>> {
    match text {
        "NaN" => Err(None),
        "Infinity" => Err(Some(Sign::None)),
        "-Infinity" => Err(Some(Sign::Negative)),
        _ => {
            let text: String = text.chars().filter(|&c| c != '+').collect();
            Decimal::try_from_str(&text).map_err(|_| None)
        }
    }
}

fn sign_display(code: i32) -> SignDisplay {
    match code {
        1 => SignDisplay::Never,
        2 => SignDisplay::Always,
        3 => SignDisplay::ExceptZero,
        4 => SignDisplay::Negative,
        _ => SignDisplay::Auto,
    }
}

// ==== Formatters ====

struct Formatter {
    key: String,
    decimal: DecimalFormatter,
    percent: Option<PercentFormatter<DecimalFormatter>>,
    compact: [Option<CompactDecimalFormatter>; 2],
}

/// Formatters by locale and grouping; recreated after eviction.
static FORMATTERS: Global<Vec<Formatter>> = Global::new(Vec::new());
const FORMATTER_CAPACITY: usize = 16;

fn grouping(code: i32) -> GroupingStrategy {
    match code {
        0 => GroupingStrategy::Never,
        1 => GroupingStrategy::Always,
        3 => GroupingStrategy::Min2,
        _ => GroupingStrategy::Auto,
    }
}

fn decimal_formatter(locale: &Locale, grouping_code: i32) -> Result<DecimalFormatter> {
    let mut options = DecimalFormatterOptions::default();
    options.grouping_strategy = Some(grouping(grouping_code));
    DecimalFormatter::try_new_with_buffer_provider(&HostProvider, DecimalFormatterPreferences::from(locale), options)
        .map_err(|_| DATA)
}

fn formatter(locale: &Locale, tag: &str, grouping_code: i32, percent: bool, compact: Option<bool>) -> Result<&'static Formatter> {
    let cache = FORMATTERS.get();
    let mut key = String::from(tag);
    key.push(char::from(b'0' + grouping_code as u8));
    let index = match cache.iter().position(|f| f.key == key) {
        Some(index) => index,
        None => {
            if cache.len() == FORMATTER_CAPACITY {
                cache.remove(0);
            }
            let decimal = decimal_formatter(locale, grouping_code)?;
            cache.push(Formatter { key, decimal, percent: None, compact: [None, None] });
            cache.len() - 1
        }
    };
    if percent && cache[index].percent.is_none() {
        let decimal = decimal_formatter(locale, grouping_code)?;
        let percent = PercentFormatter::try_new_with_decimal_formatter_unstable(
            &HostProvider.as_deserializing(),
            PercentFormatterPreferences::from(locale),
            decimal,
            Default::default(),
        )
        .map_err(|_| DATA)?;
        cache[index].percent = Some(percent);
    }
    if let Some(long) = compact {
        if cache[index].compact[long as usize].is_none() {
            let mut options = CompactDecimalFormatterOptions::default();
            options.grouping_strategy = Some(grouping(grouping_code));
            let prefs = CompactDecimalFormatterPreferences::from(locale);
            let formatter = if long {
                CompactDecimalFormatter::try_new_long_with_buffer_provider(&HostProvider, prefs, options)
            } else {
                CompactDecimalFormatter::try_new_short_with_buffer_provider(&HostProvider, prefs, options)
            }
            .map_err(|_| DATA)?;
            cache[index].compact[long as usize] = Some(formatter);
        }
    }
    Ok(&cache[index])
}

// ==== Parts ====

/// Collects formatted text and the ranges of ICU4X's decimal parts.
struct Collector {
    text: String,
    parts: Vec<(&'static str, usize, usize)>,
}

impl fmt::Write for Collector {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.text.push_str(s);
        Ok(())
    }
}

impl PartsWrite for Collector {
    type SubPartsWrite = Self;
    fn with_part(&mut self, part: Part, mut f: impl FnMut(&mut Self) -> fmt::Result) -> fmt::Result {
        let start = self.text.len();
        f(self)?;
        if part.category == "decimal" {
            self.parts.push((part.value, start, self.text.len()));
        }
        Ok(())
    }
}

fn collect(formatted: &impl Writeable) -> Collector {
    let mut collector = Collector { text: String::new(), parts: Vec::new() };
    let _ = formatted.write_to_parts(&mut collector);
    collector
}

const PERCENT_SIGNS: &[char] = &['%', '٪', '‰', '％', '﹪'];

/// A formatted value as typed parts.
type Parts = Vec<(&'static str, String)>;

/// Text outside ICU4X's parts: a percent sign, a compact suffix (any
/// non-space text in compact notation) or a literal.
fn untyped(text: &str, compact: bool, out: &mut Parts) {
    let mut rest = text;
    while !rest.is_empty() {
        let (kind, length) = match rest.chars().next() {
            Some(c) if PERCENT_SIGNS.contains(&c) => ("percentSign", c.len_utf8()),
            Some(c) if compact && !c.is_whitespace() => {
                let end = rest.find(|c: char| c.is_whitespace() || PERCENT_SIGNS.contains(&c)).unwrap_or(rest.len());
                ("compact", end)
            }
            _ => {
                let end = rest
                    .find(|c: char| PERCENT_SIGNS.contains(&c) || (compact && !c.is_whitespace()))
                    .unwrap_or(rest.len());
                ("literal", end.max(1))
            }
        };
        out.push((kind, String::from(&rest[..length])));
        rest = &rest[length..];
    }
}

/// ICU4X nests parts (an integer contains its group separators): each byte
/// belongs to the innermost part around it, and runs of the same part are
/// one part.
fn flatten(collector: &Collector, compact: bool) -> Parts {
    let text = &collector.text;
    let kind_at = |index: usize| {
        collector
            .parts
            .iter()
            .filter(|&&(_, start, end)| start <= index && index < end)
            .min_by_key(|&&(_, start, end)| end - start)
            .map(|&(kind, _, _)| kind)
    };
    let mut out = Parts::new();
    let mut at = 0;
    let mut run: Option<&'static str> = None;
    for (index, _) in text.char_indices().chain(core::iter::once((text.len(), ' '))) {
        let kind = if index < text.len() { kind_at(index) } else { Some("") };
        if index > at && kind != run {
            match run {
                Some(kind) => out.push((kind, String::from(&text[at..index]))),
                None => untyped(&text[at..index], compact, &mut out),
            }
            at = index;
        }
        if index == at {
            run = kind;
        }
    }
    out
}

fn encode(parts: &[(&str, String, &str)], with_parts: bool) -> String {
    let mut out = String::new();
    for (kind, value, source) in parts {
        if with_parts {
            if !out.is_empty() {
                out.push('\x1e');
            }
            out.push_str(kind);
            out.push('\x1f');
            out.push_str(value);
            if !source.is_empty() {
                out.push('\x1f');
                out.push_str(source);
            }
        } else {
            out.push_str(value);
        }
    }
    out
}

/// The locale's sign for `sign` and whether it precedes the number, taken
/// from formatting ±1 (for infinities and NaN, which ICU4X does not format).
fn sign_affix(formatter: &DecimalFormatter, sign: Sign) -> (String, bool) {
    let mut one = Decimal::from(1);
    one.set_sign(sign);
    let parts = flatten(&collect(&formatter.format(&one)), false);
    let wanted = if sign == Sign::Negative { "minusSign" } else { "plusSign" };
    let integer = parts.iter().position(|p| p.0 == "integer").unwrap_or(0);
    match parts.iter().position(|p| p.0 == wanted) {
        Some(index) => (parts[index].1.clone(), index <= integer),
        None => (String::from(if sign == Sign::Negative { "-" } else { "+" }), true),
    }
}

// ==== PartitionNumberPattern ====

struct Options {
    locale: Locale,
    tag: String,
    style: i32,
    digits: Digits,
    notation: i32,
    compact_long: bool,
    grouping: i32,
    signs: i32,
}

impl Options {
    fn read(args: &Args) -> Result<Self> {
        Ok(Options {
            locale: locale(args)?,
            tag: args.string(0),
            style: args.int(1, 0),
            digits: Digits::read(args),
            notation: args.int(11, 0),
            compact_long: args.int(12, 0) == 1,
            grouping: args.int(13, 2),
            signs: args.int(14, 0),
        })
    }

    fn formatter(&self) -> Result<&'static Formatter> {
        formatter(&self.locale, &self.tag, self.grouping, self.style == 1, (self.notation == 3).then_some(self.compact_long))
    }
}

/// A finite value scaled and rounded for its notation: the significand
/// and the exponent (ComputeExponent, 16.5.18).
fn scaled(x: &Decimal, options: &Options, formatter: &Formatter) -> (Decimal, i16) {
    let mut x = x.clone();
    if options.style == 1 {
        x.multiply_pow10(2);
        x.absolute.trim_start();
    }
    let exponent_for = |magnitude: i16| -> i16 {
        match options.notation {
            1 => magnitude,
            2 => magnitude.div_euclid(3) * 3,
            3 => formatter.compact[options.compact_long as usize]
                .as_ref()
                .map_or(0, |cdf| i16::from(cdf.compact_exponent_for_magnitude(magnitude))),
            _ => 0,
        }
    };
    if options.notation == 0 || x.absolute.is_zero() {
        return (round(&x, &options.digits), 0);
    }
    let magnitude = magnitude(&x);
    let mut exponent = exponent_for(magnitude);
    let scale = |exponent: i16| {
        let mut significand = x.clone();
        significand.multiply_pow10(-exponent);
        significand.absolute.trim_start();
        round(&significand, &options.digits)
    };
    let mut rounded = scale(exponent);
    // Rounding may carry into the next magnitude (9.99 to 10.0).
    let carried = self::magnitude(&rounded) + exponent;
    if carried != magnitude {
        let next = exponent_for(carried);
        if next != exponent {
            exponent = next;
            rounded = scale(exponent);
        }
    }
    (rounded, exponent)
}

/// FormatNumericToParts of one value.
fn format_value(options: &Options, text: &str) -> Result<Parts> {
    if options.style >= 2 {
        return Err(Error::Type("currency and unit styles are not supported yet"));
    }
    let formatter = options.formatter()?;
    let percent = options.style == 1;
    match value(text) {
        Ok(x) => {
            let (mut rounded, exponent) = scaled(&x, options, formatter);
            rounded.apply_sign_display(sign_display(options.signs));
            let compact = options.notation == 3;
            let collector = if compact {
                let cdf = formatter.compact[options.compact_long as usize].as_ref().ok_or(DATA)?;
                let formatted = cdf.format_with_exponent(&rounded, exponent as u8).map_err(|_| DATA)?;
                collect(&formatted)
            } else if percent {
                collect(&formatter.percent.as_ref().ok_or(DATA)?.format(&rounded))
            } else {
                collect(&formatter.decimal.format(&rounded))
            };
            let mut parts = flatten(&collector, compact);
            if options.notation == 1 || options.notation == 2 {
                parts.push(("exponentSeparator", String::from("E")));
                let power = Decimal::from(exponent as i32);
                for (kind, value) in flatten(&collect(&formatter.decimal.format(&power)), false) {
                    let kind = if kind == "minusSign" { "exponentMinusSign" } else { "exponentInteger" };
                    parts.push((kind, value));
                }
            }
            Ok(parts)
        }
        Err(special) => {
            // NaN is positive for signDisplay "always" and has no sign
            // otherwise; an infinity takes the sign display of its sign.
            let signs = options.signs;
            let (sign, symbol, kind) = match special {
                None => (if signs == 2 { Sign::Positive } else { Sign::None }, "NaN", "nan"),
                Some(Sign::Negative) => (if signs == 1 { Sign::None } else { Sign::Negative }, "∞", "infinity"),
                Some(_) => (if signs == 2 || signs == 3 { Sign::Positive } else { Sign::None }, "∞", "infinity"),
            };
            let affix = (sign != Sign::None).then(|| sign_affix(&formatter.decimal, sign));
            let sign_kind = if sign == Sign::Negative { "minusSign" } else { "plusSign" };
            let mut parts = Parts::new();
            if let Some((text, true)) = &affix {
                parts.push((sign_kind, text.clone()));
            }
            parts.push((kind, String::from(symbol)));
            if let Some((text, false)) = &affix {
                parts.push((sign_kind, text.clone()));
            }
            if percent {
                parts.push(("percentSign", String::from("%")));
            }
            Ok(parts)
        }
    }
}

fn format(args: &Args, with_parts: bool) -> Result<String> {
    let options = Options::read(args)?;
    let parts = format_value(&options, &args.string(15))?;
    let parts: Vec<_> = parts.into_iter().map(|(kind, value)| (kind, value, "")).collect();
    Ok(encode(&parts, with_parts))
}

/// PartitionNumberRangePattern (16.5.21): the two values joined by an en
/// dash, spaced when either has text around its digits; the
/// approximately sign when they format the same.
fn format_range(args: &Args, with_parts: bool) -> Result<String> {
    let options = Options::read(args)?;
    let start = format_value(&options, &args.string(15))?;
    let end = format_value(&options, &args.string(16))?;
    let mut parts: Vec<(&str, String, &str)> = Vec::new();
    if start == end {
        let sign = start.iter().position(|p| p.0 != "minusSign" && p.0 != "plusSign").unwrap_or(0);
        for (index, (kind, value)) in start.into_iter().enumerate() {
            if index == sign {
                parts.push(("approximatelySign", String::from("~"), "shared"));
            }
            parts.push((kind, value, "shared"));
        }
        return Ok(encode(&parts, with_parts));
    }
    let affixed = |side: &Parts| side.iter().any(|p| !matches!(p.0, "integer" | "group" | "decimal" | "fraction"));
    let separator = if affixed(&start) || affixed(&end) { " – " } else { "–" };
    parts.extend(start.into_iter().map(|(kind, value)| (kind, value, "startRange")));
    parts.push(("literal", String::from(separator), "shared"));
    parts.extend(end.into_iter().map(|(kind, value)| (kind, value, "endRange")));
    Ok(encode(&parts, with_parts))
}

// ==== PluralRules ====

struct Rules {
    key: String,
    rules: PluralRulesWithRanges<PluralRules>,
}

static RULES: Global<Vec<Rules>> = Global::new(Vec::new());

fn rules(args: &Args) -> Result<&'static PluralRulesWithRanges<PluralRules>> {
    let locale = locale(args)?;
    let ordinal = args.int(16, 0) == 1;
    let mut key = args.string(0);
    key.push(if ordinal { 'o' } else { 'c' });
    let cache = RULES.get();
    let index = match cache.iter().position(|r| r.key == key) {
        Some(index) => index,
        None => {
            if cache.len() == FORMATTER_CAPACITY {
                cache.remove(0);
            }
            let kind = if ordinal { PluralRuleType::Ordinal } else { PluralRuleType::Cardinal };
            let rules = PluralRulesWithRanges::try_new_with_buffer_provider(
                &HostProvider,
                PluralRulesPreferences::from(&locale),
                kind.into(),
            )
            .map_err(|_| DATA)?;
            cache.push(Rules { key, rules });
            cache.len() - 1
        }
    };
    Ok(&cache[index].rules)
}

fn category_name(category: PluralCategory) -> &'static str {
    match category {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    }
}

/// ResolvePlural (17.5.2): the category of the value after the number
/// options' rounding, with the compact exponent in compact notation.
fn category(args: &Args, rules: &PluralRules, text: &str) -> Result<PluralCategory> {
    let Ok(x) = value(text) else {
        return Ok(PluralCategory::Other);
    };
    let options = Options::read(args)?;
    if options.notation == 3 {
        let formatter = options.formatter()?;
        let (rounded, exponent) = scaled(&x, &options, formatter);
        let compact = CompactDecimal::from_significand_and_exponent(rounded, exponent as u8);
        return Ok(rules.category_for(&compact));
    }
    Ok(rules.category_for(&round(&x, &options.digits)))
}

fn select(args: &Args) -> Result<String> {
    let rules = rules(args)?;
    Ok(String::from(category_name(category(args, rules.rules(), &args.string(15))?)))
}

/// ResolvePluralRange (17.5.4).
fn select_range(args: &Args) -> Result<String> {
    let rules = rules(args)?;
    let start = category(args, rules.rules(), &args.string(15))?;
    let end = category(args, rules.rules(), &args.string(17))?;
    Ok(String::from(category_name(rules.resolve_range(start, end))))
}

/// The plural categories of the locale, in CLDR order, comma-separated.
fn categories(args: &Args) -> Result<String> {
    let rules = rules(args)?;
    let mut out = String::new();
    for category in rules.rules().categories() {
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(category_name(category));
    }
    Ok(out)
}
