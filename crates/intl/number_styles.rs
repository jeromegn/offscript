//! NumberFormat style patterns. Data is requested only on a currency/unit
//! operation. The bounded object cache owns resolved patterns; eviction is
//! harmless because the JS object's slots retain every constructor option.
use super::{DATA, Options, Parts, flatten};
use crate::parts::collect;
use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result};
use alloc::{format, string::String, vec::Vec};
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
        patterns: DataPayload<ErasedMarker<UnitsDisplayNames<'static>>>,
        rules: PluralRules,
    },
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

fn double(pattern: &DoublePlaceholderPattern, currency: &str, minus: &str) -> Template {
    let mut template = Template::new();
    for item in pattern.iter() {
        match item {
            PatternItem::Placeholder(DoublePlaceholderKey::Place0) => template.push(Item::Number),
            PatternItem::Placeholder(_) => text(&mut template, "currency", currency),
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
        optional::<CurrencySymbolsV1>(
            &locale,
            &format!("{}/{}", if display == 1 { "n" } else { "s" }, code),
        )?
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
        data.get_positive_accounting(starts, ends)
    } else {
        data.get_positive(starts, ends)
    };
    let negative = if accounting {
        data.get_negative_accounting(starts, ends)
    } else {
        data.get_negative(starts, ends)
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

fn entry(
    args: &Args,
    options: &Options,
    decimal: &DecimalFormatter,
    exponent: i16,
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
        currency(options, code, display, accounting, &minus)?
    } else {
        // ICU4X 0.6 ships no denominator-specific perUnitPattern or compound
        // names. Do not manufacture an incorrect localized denominator.
        if code.contains("-per-") {
            return Err(Error::Range(
                "ICU4X has no compound unit formatting patterns",
            ));
        }
        let width = match display {
            1 => "narrow",
            2 => "long",
            _ => "short",
        };
        Style::Unit {
            patterns: unit(&DataLocale::from(&options.locale), &code, width)?,
            rules: plural_rules(&options.locale)?,
        }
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

pub(super) fn apply(
    args: &Args,
    options: &Options,
    decimal: &DecimalFormatter,
    number: Parts,
    rounded: Option<&Decimal>,
    exponent: i16,
    sign: Sign,
) -> Result<Parts> {
    let entry = entry(args, options, decimal, exponent)?;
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
            let pattern = operands.map_or_else(
                || patterns.get().elements.get_default().1,
                |op| patterns.get().get(op, rules),
            );
            let name = names.as_ref().map_or(code.as_str(), |names| {
                operands.map_or_else(
                    || names.get().elements.get_default().1,
                    |op| names.get().get(op, rules),
                )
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
        Style::Unit { patterns, rules } => {
            let operands = operands();
            let pattern = operands.map_or_else(
                || patterns.get().elements.get_default().1,
                |op| patterns.get().get(op, rules),
            );
            let key = pattern as *const _ as *const () as usize;
            let index = match entry.resolved.iter().position(|(a, _, _)| *a == key) {
                Some(index) => index,
                None => {
                    let mut template = Template::new();
                    for item in pattern.iter() {
                        match item {
                            PatternItem::Placeholder(_) => template.push(Item::Number),
                            PatternItem::Literal(value) => {
                                let name = value.trim();
                                let start = value.len() - value.trim_start().len();
                                text(&mut template, "literal", &value[..start]);
                                text(&mut template, "unit", name);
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
