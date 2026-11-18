//! ECMA-402 number ranges over CLDR patterns. Sharing is restricted to
//! equivalent affix layers; number fields always retain their endpoint.
use super::{DATA, Formatter, Options, Parts, data, encode, format_value, scaled, value};
use crate::{Args, Error, Global, Result};
use alloc::{boxed::Box, string::String, vec::Vec};
use icu_pattern::{DoublePlaceholderKey, DoublePlaceholderPattern, PatternItem};
use icu_plurals::{PluralCategory, PluralOperands, PluralRules, PluralRulesPreferences};

struct RangeData {
    key: String,
    pattern: Box<DoublePlaceholderPattern>,
    approximate: String,
    plurals: Option<PluralRules>,
    matrix: [u8; 36],
}
static CACHE: Global<Vec<RangeData>> = Global::new(Vec::new());
fn metadata(options: &Options, plural: bool) -> Result<&'static RangeData> {
    let cache = CACHE.get();
    let i = match cache.iter().position(|e| e.key == options.tag) {
        Some(i) => i,
        None => {
            let record = data::for_locale(data::RANGE, &options.locale).ok_or(DATA)?;
            let pattern = DoublePlaceholderPattern::try_from_str(record.get(0).ok_or(DATA)?, Default::default()).map_err(|_| DATA)?;
            let approximate = record.get(1).ok_or(DATA)?.into();
            let matrix: [u8; 36] = record.get(2).ok_or(DATA)?.as_bytes().try_into().map_err(|_| DATA)?;
            if matrix.iter().any(|b| !(b'0'..=b'5').contains(b)) { return Err(DATA); }
            if cache.len() == 16 { cache.remove(0); }
            cache.push(RangeData { key: options.tag.clone(), pattern, approximate, plurals: None, matrix });cache.len()-1
        }
    };
    if plural && cache[i].plurals.is_none() {
        cache[i].plurals = Some(PluralRules::try_new_cardinal_unstable(
            &icu_provider::buf::AsDeserializingBufferProvider::as_deserializing(&crate::provider::HostProvider), PluralRulesPreferences::from(&options.locale)
        ).map_err(|_| DATA)?);
    }
    Ok(&cache[i])
}
fn numeric(kind: &str) -> bool {
    matches!(kind, "integer" | "group" | "decimal" | "fraction" | "nan" | "infinity" | "exponentSeparator" | "exponentMinusSign" | "exponentInteger")
}
fn plural(text: &str, options: &Options, formatter: &Formatter, rules: &PluralRules) -> PluralCategory {
    let Ok(number) = value(text) else { return PluralCategory::Other; };
    let (mut rounded, exponent) = scaled(&number, options, formatter);
    let operands = if options.notation == 3 {
        PluralOperands::from_significand_and_exponent(&rounded.absolute, exponent as u8)
    } else {
        if exponent != 0 { rounded.multiply_pow10(exponent); }
        PluralOperands::from(&rounded)
    };
    rules.category_for(operands)
}
#[derive(Clone, Copy)]
struct Affixes { number_start: usize, number_end: usize, outer_prefix: usize, outer_suffix: usize }
fn affixes(parts: &Parts, outer_kind: Option<&str>) -> Affixes {
    let first = parts.iter().position(|p| numeric(p.0)).unwrap_or(0);
    let end = parts.iter().rposition(|p| numeric(p.0)).map_or(parts.len(), |i| i+1);
    let mut prefix = 0;
    let mut suffix = 0;
    if let Some(kind) = outer_kind {
        if let Some(i) = parts[..first].iter().rposition(|p| p.0 == kind) {
            prefix = i+1;
            while prefix < first && parts[prefix].0 == "literal" && parts[prefix].1.chars().all(char::is_whitespace) { prefix += 1; }
        }
        if let Some(i) = parts[end..].iter().position(|p| p.0 == kind) {
            let mut at = end+i;
            while at > end && parts[at-1].0 == "literal" && parts[at-1].1.chars().all(char::is_whitespace) { at -= 1; }
            suffix = parts.len()-at;
        }
    }
    Affixes { number_start: first, number_end: end, outer_prefix: prefix, outer_suffix: suffix }
}
fn chars(parts: &[(&str, String)]) -> usize { parts.iter().map(|p| p.1.chars().count()).sum() }
fn push(out: &mut Vec<(&'static str, String, &'static str)>, kind: &'static str, value: String, source: &'static str) {
    if kind == "literal" {
        if let Some(("literal", previous, previous_source)) = out.last_mut() {
            previous.push_str(&value);
            if *previous_source != source { *previous_source = "shared"; }
            return;
        }
    }
    out.push((kind,value,source));
}
fn append(out: &mut Vec<(&'static str, String, &'static str)>, parts: impl Iterator<Item=(&'static str, String)>, source: &'static str) {
    for (kind,value) in parts { push(out,kind,value,source); }
}

pub(super) fn format(args: &Args, with_parts: bool) -> Result<String> {
    let options = Options::read(args)?;
    let a = args.string(15);let b = args.string(16);
    if a == "NaN" || b == "NaN" { return Err(Error::Range("NaN range endpoint")); }
    // All endpoint rendering and plural selection use this same locale and
    // rounding configuration. Resolve the guest cache entry once for the range.
    let formatter = options.formatter()?;
    let mut left = format_value(args, &options, formatter, &a, None)?;
    let mut right = format_value(args, &options, formatter, &b, None)?;
    let names = options.style == 3 || options.style == 2 && args.int(19,0)==3;
    if left.iter().flat_map(|p| p.1.chars()).eq(right.iter().flat_map(|p| p.1.chars())) {
        let range_data = metadata(&options, false)?;
        let has_number = left.iter().any(|p| numeric(p.0));
        // Accounting parentheses already express a complete negative pattern;
        // match ICU's omission of approximation for that signed form.
        let accounting = options.style == 2 && args.int(20,0)==1 && left.iter().any(|p| p.0 == "literal" && p.1.contains('('));
        let outer = if options.style == 3 && !(args.string(18)=="percent" && args.int(19,0)!=2) { Some("unit") } else if options.style == 2 && args.int(19,0)==3 { Some("currency") } else { None };
        let prefix = affixes(&left,outer).outer_prefix;
        let mut result = Vec::with_capacity(left.len()+1);
        for (i,(kind,value)) in left.into_iter().enumerate() {
            if i == prefix && has_number && !accounting && !range_data.approximate.is_empty() { result.push(("approximatelySign",range_data.approximate.clone(),"shared")); }
            result.push((kind,value,"shared"));
        }
        return Ok(encode(&result,with_parts));
    }
    let range_data = metadata(&options, names)?;
    if names {
        let rules = range_data.plurals.as_ref().ok_or(DATA)?;
        let index = |c| match c { PluralCategory::Zero => 0, PluralCategory::One => 1, PluralCategory::Two => 2, PluralCategory::Few => 3, PluralCategory::Many => 4, PluralCategory::Other => 5 };
        let category = match range_data.matrix[index(plural(&a, &options, formatter, rules)) * 6 + index(plural(&b, &options, formatter, rules))] {
            b'0' => PluralCategory::Zero, b'1' => PluralCategory::One, b'2' => PluralCategory::Two,
            b'3' => PluralCategory::Few, b'4' => PluralCategory::Many, _ => PluralCategory::Other,
        };
        // Packed ICU values are selected directly by the resolved category;
        // explicit 0/1 overrides apply only to individual values.
        left = format_value(args, &options, formatter, &a, Some(category))?;
        right = format_value(args, &options, formatter, &b, Some(category))?;
    }
    let unit_percent = options.style == 3 && args.string(18)=="percent" && args.int(19,0)!=2;
    let outer = if options.style == 3 && !unit_percent { Some("unit") } else if options.style == 2 && args.int(19,0)==3 { Some("currency") } else { None };
    let la = affixes(&left,outer);let ra = affixes(&right,outer);
    let outer_same = left[..la.outer_prefix] == right[..ra.outer_prefix] && left[left.len()-la.outer_suffix..] == right[right.len()-ra.outer_suffix..];
    let (lp,ls,rp,rs) = if outer_same {(la.outer_prefix,la.outer_suffix,ra.outer_prefix,ra.outer_suffix)} else {(0,0,0,0)};
    let left_prefix = &left[lp..la.number_start];let left_suffix = &left[la.number_end..left.len()-ls];
    let right_prefix = &right[rp..ra.number_start];let right_suffix = &right[ra.number_end..right.len()-rs];
    let scientific = left.iter().chain(&right).any(|p| p.0=="exponentSeparator");
    let only_signs = left_prefix.iter().chain(left_suffix).all(|p| matches!(p.0,"literal"|"minusSign"|"plusSign"));
    let middle_same = outer_same && left_prefix == right_prefix && left_suffix == right_suffix;
    let share_middle = middle_same && chars(left_prefix)+chars(left_suffix)>1 && !(scientific && only_signs);
    let (left_prefix_count,left_suffix_count,right_prefix_count,right_suffix_count) = if share_middle {
        (la.number_start,left.len()-la.number_end,ra.number_start,right.len()-ra.number_end)
    } else {(lp,ls,rp,rs)};
    let compact_both = left.iter().any(|p|p.0=="compact") && right.iter().any(|p|p.0=="compact");
    let spacing = scientific || !share_middle && (compact_both || left_prefix.iter().chain(left_suffix).chain(right_prefix).chain(right_suffix)
        .any(|p| matches!(p.0,"minusSign"|"plusSign"|"currency"|"percentSign")));
    let left_count = left.len()-left_prefix_count-left_suffix_count;
    let right_count = right.len()-right_prefix_count-right_suffix_count;
    let mut output = Vec::with_capacity(left.len()+right.len()+2);
    let mut left = left.into_iter();let mut right = right.into_iter();
    append(&mut output,left.by_ref().take(left_prefix_count),"shared");
    for _ in 0..right_prefix_count { right.next(); }
    let mut after_start = false;
    for item in range_data.pattern.iter() {
        match item {
            PatternItem::Placeholder(DoublePlaceholderKey::Place0) => { append(&mut output,left.by_ref().take(left_count),"startRange");after_start=true; }
            PatternItem::Placeholder(DoublePlaceholderKey::Place1) => { append(&mut output,right.by_ref().take(right_count),"endRange");after_start=false; }
            PatternItem::Literal(text) => {
                let before = spacing && after_start && !text.starts_with(char::is_whitespace);
                let after = spacing && after_start && !text.ends_with(char::is_whitespace);
                let mut value = String::with_capacity(text.len()+usize::from(before)+usize::from(after));
                if before { value.push(' '); }
                value.push_str(text);
                if after { value.push(' '); }
                push(&mut output,"literal",value,"shared");
            }
        }
    }
    append(&mut output,left,"shared");
    Ok(encode(&output,with_parts))
}
