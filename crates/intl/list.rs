//! Intl.ListFormat (ECMA-402 13) over ICU4X's list formatter.
//!
//! | index | operand |
//! | --- | --- |
//! | 0 | locale |
//! | 1 | type: 0 conjunction, 1 disjunction, 2 unit |
//! | 2 | style: 0 long, 1 short, 2 narrow |
//! | 3 | the elements, concatenated |
//! | 4 | the elements' lengths in UTF-16 units, comma-separated |
//!
//! The output is the pattern's literals around and between the elements,
//! separated by U+001F: one more literal than there are elements. The
//! JavaScript layer puts its own element strings between them, so elements
//! come back exactly as given (lone surrogates included) and can contain
//! any code unit. The engine still sees the elements: some locales choose a
//! pattern by the element that follows (Spanish "y" before "i").

use crate::parts::collect;
use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result, Value};
use alloc::string::String;
use alloc::vec::Vec;
use icu_list::options::{ListFormatterOptions, ListLength};
use icu_list::{ListFormatter, ListFormatterPreferences};
use icu_locale_core::Locale;
use icu_provider::buf::AsDeserializingBufferProvider;

pub(crate) const LIST_FORMAT: u32 = 400;

pub(crate) fn call(op: u32, args: &Args) -> Result<Value> {
    match op {
        LIST_FORMAT => format(args).map(Value::Text),
        _ => Err(Error::Type("unknown ListFormat operation")),
    }
}

struct Entry {
    locale: Vec<u16>,
    options: [i32; 2],
    formatter: ListFormatter,
}

/// Formatters by locale, type and style, most recently used last.
static FORMATTERS: Global<Vec<Entry>> = Global::new(Vec::new());
const CAPACITY: usize = 4;

fn formatter(args: &Args) -> Result<&'static ListFormatter> {
    let locale = args.units(0);
    let options = [args.int(1, 0), args.int(2, 0)];
    let cache = FORMATTERS.get();
    match cache.iter().rposition(|entry| entry.options == options && entry.locale == locale) {
        Some(index) if index + 1 == cache.len() => {}
        Some(index) => {
            let entry = cache.remove(index);
            cache.push(entry);
        }
        None => {
            let tag = Locale::try_from_str(&args.string(0)).map_err(|_| Error::Range("invalid locale"))?;
            let prefs = ListFormatterPreferences::from(&tag);
            let length = match options[1] {
                1 => ListLength::Short,
                2 => ListLength::Narrow,
                _ => ListLength::Wide,
            };
            let list_options = ListFormatterOptions::default().with_length(length);
            let provider = HostProvider.as_deserializing();
            let formatter = match options[0] {
                1 => ListFormatter::try_new_or_unstable(&provider, prefs, list_options),
                2 => ListFormatter::try_new_unit_unstable(&provider, prefs, list_options),
                _ => ListFormatter::try_new_and_unstable(&provider, prefs, list_options),
            }
            .map_err(|_| Error::Range("Intl list data is missing for this locale"))?;
            if cache.len() == CAPACITY {
                cache.remove(0);
            }
            cache.push(Entry { locale: locale.to_vec(), options, formatter });
        }
    }
    Ok(&cache[cache.len() - 1].formatter)
}

fn format(args: &Args) -> Result<String> {
    let formatter = formatter(args)?;
    let units = args.units(3);
    let mut elements = Vec::new();
    let mut offset = 0;
    let lengths = args.string(4);
    for length in lengths.split(',').filter(|length| !length.is_empty()) {
        let length: usize = length.parse().map_err(|_| Error::Type("invalid list lengths"))?;
        let end = offset + length;
        let element = units.get(offset..end).ok_or(Error::Type("invalid list lengths"))?;
        elements.push(String::from_utf16_lossy(element));
        offset = end;
    }
    let collected = collect(&formatter.format(elements.iter().map(String::as_str)));
    let mut output = String::new();
    let mut position = 0;
    for &(_, name, start, end) in collected.parts.iter().filter(|&&(category, ..)| category == "list") {
        if name == "element" {
            output.push_str(&collected.text[position..start]);
            output.push('\u{1f}');
            position = end;
        }
    }
    output.push_str(&collected.text[position..]);
    Ok(output)
}
