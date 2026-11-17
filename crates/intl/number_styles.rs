//! NumberFormat style patterns. Data is requested only on a currency/unit
//! operation. The bounded object cache owns resolved patterns; eviction is
//! harmless because the JS object's slots retain every constructor option.
use super::{DATA, Options, Parts, flatten};
use crate::parts::collect;
use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result};
use alloc::{boxed::Box, format, string::String, vec::Vec};
use fixed_decimal::{Decimal, Sign};
use icu_decimal::{DecimalFormatter, DecimalFormatterPreferences};
use icu_experimental::dimension::provider::currency::{
    essentials::CurrencyEssentialsV1, extended::CurrencyExtendedDataV1,
    patterns::CurrencyPatternsDataV1, symbols::CurrencySymbolsV1,
};
use icu_experimental::dimension::provider::units::{
    categorized_display_names::*, display_names::UnitsDisplayNames,
};
use icu_locale_core::{DataLocale, Locale};
use icu_pattern::{DoublePlaceholderKey, DoublePlaceholderPattern, PatternItem};
use icu_plurals::{PluralOperands, PluralRules, PluralRulesPreferences};
use icu_provider::{buf::AsDeserializingBufferProvider, marker::ErasedMarker, prelude::*};
use writeable::Writeable;

// Currency precision is locale-independent CLDR data. It is needed by
// standard-currency construction (including resolvedOptions), never by a
// decimal/unit constructor. Keep one zero-copy payload for the engine lifetime.
use icu_experimental::dimension::{
    currency::CurrencyType, provider::currency::fractions::CurrencyFractionsV1,
};
static FRACTIONS: Global<Option<DataPayload<CurrencyFractionsV1>>> = Global::new(None);

pub(super) fn currency_digits(code: &str) -> Result<u8> {
    let currency =
        CurrencyType::try_from_str(code).map_err(|_| Error::Range("invalid currency code"))?;
    let cached = FRACTIONS.get();
    if cached.is_none() {
        *cached = Some(load::<CurrencyFractionsV1>(&DataLocale::default(), "").map_err(|_| DATA)?);
    }
    Ok(cached.as_ref().ok_or(DATA)?.get().resolve(currency).digits)
}

// Templates use a number placeholder and typed text. Compiling the CLDR
// patterns happens at most once per cached object and plural variant.
#[derive(Clone)]
enum Item {
    Number,
    Text(&'static str, String),
}
type Template = Vec<Item>;

struct Entry {
    // Object identities are local to a realm. Locale/options also participate
    // in the key, since multiple realms share an engine instance.
    object: f64,
    locale: Vec<u16>,
    unit: Vec<u16>,
    style: i32,
    display: i32,
    accounting: bool,
    numeric_spacing: bool,
    data: Style,
    plus: Template,
    minus: Template,
    resolved: Vec<(usize, usize, Template)>,
}

enum Style {
    Currency {
        positive: Template,
        negative: Template,
    },
    Name {
        patterns: DataPayload<CurrencyPatternsDataV1>,
        names: Option<DataPayload<CurrencyExtendedDataV1>>,
        code: String,
        rules: PluralRules,
    },
    Unit {
        patterns: UnitPatterns,
        rules: PluralRules,
        composition: Option<Composition>,
    },
}

enum UnitPatterns {
    Icu(DataPayload<ErasedMarker<UnitsDisplayNames<'static>>>),
    Supplement(super::data::Record),
}

enum Composition {
    Per(Box<icu_pattern::SinglePlaceholderPattern>),
    Generic { pattern: Box<DoublePlaceholderPattern>, denominator: String },
}
impl Composition {
    fn apply(&self, numerator: &icu_pattern::SinglePlaceholderPattern) -> Result<Box<icu_pattern::SinglePlaceholderPattern>> {
        let formatted = numerator.interpolate(("{0}",));
        let numerator = formatted.write_to_string();
        let combined = match self {
            Self::Per(pattern) => pattern.interpolate((numerator.as_ref(),)).write_to_string().into_owned(),
            Self::Generic { pattern, denominator } => pattern.interpolate((numerator.as_ref(), denominator.as_str())).write_to_string().into_owned(),
        };
        icu_pattern::SinglePlaceholderPattern::try_from_str(&combined, Default::default()).map_err(|_| UNIT_DATA)
    }
}

static ENTRIES: Global<Vec<Entry>> = Global::new(Vec::new());
const CAPACITY: usize = 32;
const UNIT_DATA: Error = Error::Range("ICU4X has no formatting data for this unit");

fn load<M: DataMarker>(
    locale: &DataLocale,
    attributes: &str,
) -> core::result::Result<DataPayload<M>, DataError>
where
    for<'a> icu_provider::buf::DeserializingBufferProvider<'a, HostProvider>: DataProvider<M>,
{
    let attributes = DataMarkerAttributes::try_from_str(attributes)
        .map_err(|_| DataErrorKind::InvalidRequest.into_error())?;
    DataProvider::<M>::load(
        &HostProvider.as_deserializing(),
        DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attributes, locale),
            ..Default::default()
        },
    )
    .map(|response| response.payload)
}

fn optional<M: DataMarker>(locale: &DataLocale, attributes: &str) -> Result<Option<DataPayload<M>>>
where
    for<'a> icu_provider::buf::DeserializingBufferProvider<'a, HostProvider>: DataProvider<M>,
{
    match load::<M>(locale, attributes) {
        Ok(data) => Ok(Some(data)),
        Err(error) if error.kind == DataErrorKind::IdentifierNotFound => Ok(None),
        Err(_) => Err(DATA),
    }
}

fn text(template: &mut Template, kind: &'static str, value: &str) {
    if value.is_empty() {
        return;
    }
    if let Some(Item::Text(previous_kind, previous)) = template.last_mut() {
        if *previous_kind == kind {
            previous.push_str(value);
            return;
        }
    }
    template.push(Item::Text(kind, String::from(value)));
}

fn localized_text(template: &mut Template, kind: &'static str, value: &str) {
    for c in value.chars() {
        let kind = if matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2066}'..='\u{2069}') { "literal" } else { kind };
        text(template, kind, c.encode_utf8(&mut [0; 4]));
    }
}

fn double(pattern: &DoublePlaceholderPattern, currency: &str, minus: &str) -> Template {
    let mut template = Template::new();
    for item in pattern.iter() {
        match item {
            PatternItem::Placeholder(DoublePlaceholderKey::Place0) => template.push(Item::Number),
            PatternItem::Placeholder(_) => localized_text(&mut template, "currency", currency),
            PatternItem::Literal(value) => {
                // Explicit negative patterns can put the sign after the symbol
                // or after the number. Parentheses remain literal parts.
                let mut rest = value;
                while !minus.is_empty() {
                    let Some(index) = rest.find(minus) else { break };
                    text(&mut template, "literal", &rest[..index]);
                    text(&mut template, "minusSign", minus);
                    rest = &rest[index + minus.len()..];
                }
                text(&mut template, "literal", rest);
            }
        }
    }
    template
}

fn sign_template(decimal: &DecimalFormatter, sign: Sign) -> Template {
    let mut one = Decimal::from(1);
    one.set_sign(sign);
    flatten(&collect(&decimal.format(&one)), false)
        .into_iter()
        .map(|(kind, value)| {
            if kind == "integer" {
                Item::Number
            } else {
                Item::Text(kind, value)
            }
        })
        .collect()
}

fn substitute(template: &Template, number: &Template) -> Template {
    let mut result = Template::new();
    for item in template {
        match item {
            Item::Number => result.extend(number.iter().cloned()),
            Item::Text(kind, value) => text(&mut result, kind, value),
        }
    }
    result
}

fn plural_rules(locale: &Locale) -> Result<PluralRules> {
    PluralRules::try_new_cardinal_unstable(
        &HostProvider.as_deserializing(),
        PluralRulesPreferences::from(locale),
    )
    .map_err(|_| DATA)
}

fn currency(
    options: &Options,
    code: String,
    display: i32,
    accounting: bool,
    minus: &Template,
    numeric_spacing: bool,
) -> Result<Style> {
    let locale = DataLocale::from(&options.locale);
    if display == 3 {
        let patterns = load::<CurrencyPatternsDataV1>(&locale, "").map_err(|_| DATA)?;
        let names = optional::<CurrencyExtendedDataV1>(&locale, &code)?;
        return Ok(Style::Name {
            patterns,
            names,
            code,
            rules: plural_rules(&options.locale)?,
        });
    }
    // Currency essentials have numbering-system attributes, with the locale's
    // default pattern as fallback when that system has no special patterns.
    let prefs = DecimalFormatterPreferences::from(&options.locale);
    let essentials = if let Some(id) = prefs.nu_id(&locale) {
        optional::<CurrencyEssentialsV1>(&locale, id.marker_attributes.as_str())?
    } else {
        None
    };
    let essentials = match essentials {
        Some(data) => data,
        None => load::<CurrencyEssentialsV1>(&locale, "").map_err(|_| DATA)?,
    };
    let symbol = if display == 2 {
        None
    } else {
        let narrow = optional::<CurrencySymbolsV1>(
            &locale, &format!("{}/{}", if display == 1 { "n" } else { "s" }, code),
        )?;
        if display == 1 && narrow.is_none() { optional::<CurrencySymbolsV1>(&locale, &format!("s/{code}"))? } else { narrow }
    };
    let (symbol, starts, ends) = match &symbol {
        Some(data) => (
            data.get().as_str(),
            data.get().starts_with_letter(),
            data.get().ends_with_letter(),
        ),
        None => (code.as_str(), true, true),
    };
    let data = essentials.get();
    let positive = if accounting {
        data.get_positive_accounting(starts && numeric_spacing, ends && numeric_spacing)
    } else {
        data.get_positive(starts && numeric_spacing, ends && numeric_spacing)
    };
    let negative = if accounting {
        data.get_negative_accounting(starts && numeric_spacing, ends && numeric_spacing)
    } else {
        data.get_negative(starts && numeric_spacing, ends && numeric_spacing)
    };
    let minus_text = minus
        .iter()
        .find_map(|item| match item {
            Item::Text("minusSign", value) => Some(value.as_str()),
            _ => None,
        })
        .unwrap_or("-");
    let positive = double(positive, symbol, "");
    let negative = match negative {
        Some(pattern) => double(pattern, symbol, minus_text),
        None => substitute(minus, &positive),
    };
    Ok(Style::Currency { positive, negative })
}

fn unit(
    locale: &DataLocale,
    unit: &str,
    width: &str,
) -> Result<DataPayload<ErasedMarker<UnitsDisplayNames<'static>>>> {
    let attr = format!("{width}-{unit}");
    macro_rules! category {
        ($($marker:ty),*) => {{
            $(if let Some(data) = optional::<$marker>(locale, &attr)? { return Ok(data.cast()); })*
            Err(UNIT_DATA)
        }};
    }
    match unit {
        "acre" | "hectare" => category!(
            UnitsNamesAreaCoreV1,
            UnitsNamesAreaExtendedV1,
            UnitsNamesAreaOutlierV1
        ),
        "day" | "hour" | "microsecond" | "millisecond" | "minute" | "month" | "nanosecond"
        | "second" | "week" | "year" => category!(
            UnitsNamesDurationCoreV1,
            UnitsNamesDurationExtendedV1,
            UnitsNamesDurationOutlierV1
        ),
        "centimeter" | "foot" | "inch" | "kilometer" | "meter" | "mile" | "mile-scandinavian"
        | "millimeter" | "yard" => category!(
            UnitsNamesLengthCoreV1,
            UnitsNamesLengthExtendedV1,
            UnitsNamesLengthOutlierV1
        ),
        "gram" | "kilogram" | "ounce" | "pound" | "stone" => category!(
            UnitsNamesMassCoreV1,
            UnitsNamesMassExtendedV1,
            UnitsNamesMassOutlierV1
        ),
        "fluid-ounce" | "gallon" | "liter" | "milliliter" => category!(
            UnitsNamesVolumeCoreV1,
            UnitsNamesVolumeExtendedV1,
            UnitsNamesVolumeOutlierV1
        ),
        _ => Err(UNIT_DATA),
    }
}

fn unit_patterns(options: &Options, code: &str, display: i32) -> Result<UnitPatterns> {
    let width = match display { 1 => "narrow", 2 => "long", _ => "short" };
    let locale = DataLocale::from(&options.locale);
    if let Ok(patterns) = unit(&locale, code, width) { return Ok(UnitPatterns::Icu(patterns)); }
    let index = super::data::UNITS.iter().position(|unit| *unit == code).ok_or(UNIT_DATA)?;
    let attr = alloc::format!("{}", display as usize * 45 + index);
    let special = if code == "percent" && display != 2 {
        let prefs = DecimalFormatterPreferences::from(&options.locale);
        prefs.nu_id(&locale).and_then(|id| super::data::Record::load(super::data::PERCENT, &locale, id.marker_attributes.as_str()))
            .or_else(|| super::data::Record::load(super::data::PERCENT, &locale, ""))
    } else { None };
    Ok(UnitPatterns::Supplement(special.or_else(|| super::data::Record::load(super::data::UNIT, &locale, &attr)).ok_or(UNIT_DATA)?))
}

fn unit_style(options: &Options, code: &str, display: i32) -> Result<Style> {
    let rules = plural_rules(&options.locale)?;
    let Some((numerator, denominator)) = code.split_once("-per-") else {
        return Ok(Style::Unit { patterns: unit_patterns(options, code, display)?, rules, composition: None });
    };
    let locale = DataLocale::from(&options.locale);
    let n = super::data::UNITS.iter().position(|u| *u == numerator).ok_or(UNIT_DATA)?;
    let d = super::data::UNITS.iter().position(|u| *u == denominator).ok_or(UNIT_DATA)?;
    // CLDR precomposed compound names take precedence over synthesis.
    let attr = format!("{}", 135 + display as usize * 2025 + n * 45 + d);
    if let Some(record) = super::data::Record::load(super::data::UNIT, &locale, &attr) {
        return Ok(Style::Unit { patterns: UnitPatterns::Supplement(record), rules, composition: None });
    }
    let patterns = unit_patterns(options, numerator, display)?;
    let attr = format!("{}", display as usize * 45 + d);
    let composition = if let Some(record) = super::data::Record::load(super::data::PER, &locale, &attr) {
        Composition::Per(icu_pattern::SinglePlaceholderPattern::try_from_str(record.get(0).ok_or(UNIT_DATA)?, Default::default()).map_err(|_| UNIT_DATA)?)
    } else {
        let record = super::data::Record::load(super::data::COMPOSE, &locale, &format!("{display}")).ok_or(UNIT_DATA)?;
        let denominator = unit_patterns(options, denominator, display)?;
        let one = Decimal::from(1);
        let text = match &denominator {
            UnitPatterns::Icu(data) => data.get().get(PluralOperands::from(&one), &rules).interpolate(("",)).write_to_string().trim().into(),
            UnitPatterns::Supplement(data) => icu_pattern::SinglePlaceholderPattern::try_from_str(data.plural(icu_plurals::PluralCategory::One)?, Default::default()).map_err(|_| UNIT_DATA)?.interpolate(("",)).write_to_string().trim().into(),
        };
        Composition::Generic { pattern: DoublePlaceholderPattern::try_from_str(record.get(0).ok_or(UNIT_DATA)?, Default::default()).map_err(|_| UNIT_DATA)?, denominator: text }
    };
    Ok(Style::Unit { patterns, rules, composition: Some(composition) })
}

fn entry(
    args: &Args,
    options: &Options,
    decimal: &DecimalFormatter,
    exponent: i16,
    numeric_spacing: bool,
) -> Result<&'static mut Entry> {
    let object = args.number(21);
    let display = args.int(19, 0);
    // CLDR compact currency patterns use the standard sign once a compact
    // exponent is selected; values below that threshold keep accounting.
    let accounting = args.int(20, 0) == 1 && !(options.notation == 3 && exponent != 0);
    let cache = ENTRIES.get();
    if let Some(index) = cache.iter().rposition(|entry| {
        entry.object == object
            && entry.locale == args.units(0)
            && entry.unit == args.units(18)
            && entry.style == options.style
            && entry.display == display
            && entry.accounting == accounting
            && entry.numeric_spacing == numeric_spacing
    }) {
        if index + 1 != cache.len() {
            let entry = cache.remove(index);
            cache.push(entry);
        }
        return Ok(cache.last_mut().unwrap());
    }
    let plus = sign_template(decimal, Sign::Positive);
    let minus = sign_template(decimal, Sign::Negative);
    let code = args.string(18);
    let data = if options.style == 2 {
        currency(options, code, display, accounting, &minus, numeric_spacing)?
    } else {
        unit_style(options, &code, display)?
    };
    if cache.len() == CAPACITY {
        cache.remove(0);
    }
    cache.push(Entry {
        object,
        locale: args.units(0).to_vec(),
        unit: args.units(18).to_vec(),
        style: options.style,
        display,
        accounting,
        numeric_spacing,
        data,
        plus,
        minus,
        resolved: Vec::new(),
    });
    Ok(cache.last_mut().unwrap())
}

fn render(template: &Template, number: Parts) -> Parts {
    let mut out = Parts::new();
    // All CLDR number patterns have one number placeholder.
    let mut number = Some(number);
    for item in template {
        match item {
            Item::Number => out.extend(number.take().unwrap_or_default()),
            Item::Text(kind, value) => out.push((*kind, value.clone())),
        }
    }
    out
}

macro_rules! category_value {
    ($elements:expr, $category:expr) => {{
        let unpacked = $elements.decode();
        match $category {
            icu_plurals::PluralCategory::Zero => unpacked.zero().1,
            icu_plurals::PluralCategory::One => unpacked.one().1,
            icu_plurals::PluralCategory::Two => unpacked.two().1,
            icu_plurals::PluralCategory::Few => unpacked.few().1,
            icu_plurals::PluralCategory::Many => unpacked.many().1,
            icu_plurals::PluralCategory::Other => unpacked.other().1,
        }
    }};
}

pub(super) fn apply(
    args: &Args,
    options: &Options,
    decimal: &DecimalFormatter,
    number: Parts,
    rounded: Option<&Decimal>,
    exponent: i16,
    sign: Sign,
    range_plural: Option<icu_plurals::PluralCategory>,
) -> Result<Parts> {
    let entry = entry(args, options, decimal, exponent, options.style != 2 || rounded.is_some())?;
    // Currency symbols need no plural operands. Resolve them only for a
    // plural-sensitive style, and restore the full rounded scientific value.
    let operands = || {
        rounded.map(|value| {
            if options.notation == 3 {
                PluralOperands::from_significand_and_exponent(&value.absolute, exponent as u8)
            } else if exponent != 0 {
                let mut full = value.clone();
                full.multiply_pow10(exponent);
                PluralOperands::from(&full)
            } else {
                PluralOperands::from(value)
            }
        })
    };
    match &entry.data {
        Style::Currency { positive, negative } => {
            let body = render(
                if sign == Sign::Negative {
                    negative
                } else {
                    positive
                },
                number,
            );
            Ok(if sign == Sign::Positive {
                render(&entry.plus, body)
            } else {
                body
            })
        }
        Style::Name {
            patterns,
            names,
            code,
            rules,
        } => {
            let operands = operands();
            let pattern = if let Some(category) = range_plural { category_value!(patterns.get().elements, category) } else {
                operands.map_or_else(|| patterns.get().elements.get_default().1, |op| patterns.get().get(op, rules))
            };
            let name = names.as_ref().map_or(code.as_str(), |names| {
                if let Some(category) = range_plural { category_value!(names.get().elements, category) } else {
                    operands.map_or_else(|| names.get().elements.get_default().1, |op| names.get().get(op, rules))
                }
            });
            let key = (
                pattern as *const _ as *const () as usize,
                name.as_ptr() as usize,
            );
            let index = match entry.resolved.iter().position(|(a, b, _)| (*a, *b) == key) {
                Some(index) => index,
                None => {
                    if entry.resolved.len() == 16 {
                        entry.resolved.remove(0);
                    }
                    entry
                        .resolved
                        .push((key.0, key.1, double(pattern, name, "")));
                    entry.resolved.len() - 1
                }
            };
            let body = render(&entry.resolved[index].2, number);
            Ok(match sign {
                Sign::Negative => render(&entry.minus, body),
                Sign::Positive => render(&entry.plus, body),
                _ => body,
            })
        }
        Style::Unit { patterns, rules, composition } => {
            let operands = operands();
            let (key, raw) = match patterns {
                UnitPatterns::Icu(patterns) => {
                    let pattern = if let Some(category) = range_plural { category_value!(patterns.get().elements, category) } else {
                        operands.map_or_else(|| patterns.get().elements.get_default().1, |op| patterns.get().get(op, rules))
                    };
                    (pattern as *const _ as *const () as usize, Some(pattern))
                }
                UnitPatterns::Supplement(record) => {
                    let category = range_plural.unwrap_or_else(|| operands.map_or(icu_plurals::PluralCategory::Other, |op| rules.category_for(op)));
                    let pattern = record.plural(category)?;
                    (pattern.as_ptr() as usize, None)
                }
            };
            let index = match entry.resolved.iter().position(|(a, _, _)| *a == key) {
                Some(index) => index,
                None => {
                    let mut template = Template::new();
                    let generated;
                    let pattern = if let Some(pattern) = raw { pattern } else {
                        let UnitPatterns::Supplement(record) = patterns else { unreachable!() };
                        let category = range_plural.unwrap_or_else(|| operands.map_or(icu_plurals::PluralCategory::Other, |op| rules.category_for(op)));
                        generated = icu_pattern::SinglePlaceholderPattern::try_from_str(record.plural(category)?, Default::default()).map_err(|_| UNIT_DATA)?;
                        &generated
                    };
                    let composed;
                    let pattern = if let Some(composition) = composition { composed = composition.apply(pattern)?; &composed } else { pattern };
                    for item in pattern.iter() {
                        match item {
                            PatternItem::Placeholder(_) => template.push(Item::Number),
                            PatternItem::Literal(value) => {
                                let name = value.trim();
                                let start = value.len() - value.trim_start().len();
                                text(&mut template, "literal", &value[..start]);
                                localized_text(&mut template, "unit", name);
                                let end = value.trim_end().len().max(start);
                                text(&mut template, "literal", &value[end..]);
                            }
                        }
                    }
                    if entry.resolved.len() == 16 {
                        entry.resolved.remove(0);
                    }
                    entry.resolved.push((key, 0, template));
                    entry.resolved.len() - 1
                }
            };
            let number = match sign {
                Sign::Negative => render(&entry.minus, number),
                Sign::Positive => render(&entry.plus, number),
                _ => number,
            };
            Ok(render(&entry.resolved[index].2, number))
        }
    }
}

// ICU4X PercentFormatter's Writeable implementation drops its decimal parts.
// Resolve its actual CLDR patterns once and splice typed numeric parts into
// them, after scientific/compact notation has formatted the numeric value.
pub(super) struct Percent {
    positive: Template,
    negative: Template,
    plus: Template,
}

impl Percent {
    pub(super) fn new(locale: &Locale) -> Result<Self> {
        if let Some(record) = super::data::exact_for_locale(super::data::PERCENT, locale) {
            let positive = record.get(5).ok_or(DATA)?.replace("{0}", "\x01");
            let signed = record.get(6).ok_or(DATA)?.replace("{0}", "\x01");
            return Ok(Self {
                positive: percent_template(&positive, None),
                negative: percent_template(&signed, Some(("minusSign", record.get(8).ok_or(DATA)?))),
                plus: percent_template(&signed, Some(("plusSign", record.get(7).ok_or(DATA)?))),
            });
        }

        use icu_experimental::dimension::provider::percent::PercentEssentialsV1;
        let data_locale = DataLocale::from(locale);
        let prefs = DecimalFormatterPreferences::from(locale);
        let data = if let Some(id) = prefs.nu_id(&data_locale) {
            optional::<PercentEssentialsV1>(&data_locale, id.marker_attributes.as_str())?
        } else {
            None
        };
        let data = match data {
            Some(data) => data,
            None => load::<PercentEssentialsV1>(&data_locale, "").map_err(|_| DATA)?,
        };
        let data = data.get();
        let positive = data
            .unsigned_pattern
            .interpolate(("\x01",))
            .write_to_string()
            .into_owned();
        let signed = data
            .signed_pattern
            .interpolate(("\x01", "\x02"))
            .write_to_string()
            .into_owned();
        Ok(Self {
            positive: percent_template(&positive, None),
            negative: percent_template(&signed, Some(("minusSign", &data.minus_sign))),
            plus: percent_template(&signed, Some(("plusSign", &data.plus_sign))),
        })
    }

    pub(super) fn format(&self, number: &impl Writeable, sign: Sign) -> String {
        let template = match sign {
            Sign::Negative => &self.negative,
            Sign::Positive => &self.plus,
            _ => &self.positive,
        };
        let mut output = String::new();
        for item in template {
            match item {
                Item::Number => {
                    let _ = number.write_to(&mut output);
                }
                Item::Text(_, value) => output.push_str(value),
            }
        }
        output
    }

    pub(super) fn apply(&self, number: Parts, sign: Sign) -> Parts {
        render(
            match sign {
                Sign::Negative => &self.negative,
                Sign::Positive => &self.plus,
                _ => &self.positive,
            },
            number,
        )
    }
}

fn percent_template(pattern: &str, sign: Option<(&'static str, &str)>) -> Template {
    let mut template = Template::new();
    for c in pattern.chars() {
        if c == '\x01' {
            template.push(Item::Number);
        } else if c == '\x02' {
            if let Some((kind, sign)) = sign {
                for c in sign.chars() {
                    let kind = if matches!(
                        c,
                        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2066}'..='\u{2069}'
                    ) {
                        "literal"
                    } else {
                        kind
                    };
                    text(&mut template, kind, c.encode_utf8(&mut [0; 4]));
                }
            }
        } else {
            let kind = if super::PERCENT_SIGNS.contains(&c) {
                "percentSign"
            } else {
                "literal"
            };
            text(&mut template, kind, c.encode_utf8(&mut [0; 4]));
        }
    }
    template
}
