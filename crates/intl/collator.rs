//! Intl.Collator (ECMA-402 10) over ICU4X's collator. ICU4X compares the
//! canonical decompositions, so canonically equivalent strings compare
//! equal, as `String.prototype.localeCompare` requires.
//!
//! | index | operand |
//! | --- | --- |
//! | 0 | locale, with `-u-co-`, `-u-kf-` and `-u-kn-` when resolved |
//! | 1 | usage: 0 sort, 1 search |
//! | 2 | sensitivity: 0 base, 1 accent, 2 case, 3 variant |
//! | 3 | ignorePunctuation: 0 or 1 |
//! | 4 | numeric: 0 or 1 |
//! | 5 | caseFirst: 0 upper, 1 lower, 2 false |
//! | 6, 7 | the two strings |

use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result, Value};
use alloc::vec::Vec;
use core::cmp::Ordering;
use icu_collator::options::{AlternateHandling, CaseLevel, CollatorOptions, Strength};
use icu_collator::preferences::{CollationCaseFirst, CollationNumericOrdering, CollationType};
use icu_collator::provider::CollationTailoringV1;
use icu_collator::{Collator, CollatorPreferences};
use icu_locale_core::Locale;
use icu_provider::buf::AsDeserializingBufferProvider;
use icu_provider::prelude::*;

pub(crate) const COLL_COMPARE: u32 = 300;
pub(crate) const COLL_HAS_COLLATION: u32 = 301;
pub(crate) const COLL_DEFAULT_IGNORE_PUNCTUATION: u32 = 302;

pub(crate) fn call(op: u32, args: &Args) -> Result<Value> {
    match op {
        COLL_COMPARE => compare(args).map(Value::Number),
        COLL_HAS_COLLATION => Ok(Value::Boolean(has_collation(&args.string(0), &args.string(1)))),
        COLL_DEFAULT_IGNORE_PUNCTUATION => default_ignore_punctuation(args).map(Value::Boolean),
        _ => Err(Error::Type("unknown Collator operation")),
    }
}

const DATA: Error = Error::Range("Intl collation data is missing for this locale");

fn options(args: &Args) -> CollatorOptions {
    let mut options = CollatorOptions::default();
    let (strength, case_level) = match args.int(2, 3) {
        0 => (Strength::Primary, CaseLevel::Off),
        1 => (Strength::Secondary, CaseLevel::Off),
        2 => (Strength::Primary, CaseLevel::On),
        _ => (Strength::Tertiary, CaseLevel::Off),
    };
    options.strength = Some(strength);
    options.case_level = Some(case_level);
    options.alternate_handling =
        Some(if args.int(3, 0) == 1 { AlternateHandling::Shifted } else { AlternateHandling::NonIgnorable });
    options
}

fn prefs(args: &Args) -> Result<CollatorPreferences> {
    let locale = Locale::try_from_str(&args.string(0)).map_err(|_| Error::Range("invalid locale"))?;
    let mut prefs = CollatorPreferences::from(&locale);
    if args.int(1, 0) == 1 {
        prefs.collation_type = Some(CollationType::Search);
    }
    prefs.numeric_ordering =
        Some(if args.int(4, 0) == 1 { CollationNumericOrdering::True } else { CollationNumericOrdering::False });
    prefs.case_first = Some(match args.int(5, 2) {
        0 => CollationCaseFirst::Upper,
        1 => CollationCaseFirst::Lower,
        _ => CollationCaseFirst::False,
    });
    Ok(prefs)
}

struct Entry {
    locale: Vec<u16>,
    options: [i32; 5],
    collator: Collator,
}

/// Collators by locale and options, most recently used last; an evicted
/// one is created again from the provider's cached data.
static COLLATORS: Global<Vec<Entry>> = Global::new(Vec::new());
const CAPACITY: usize = 8;

fn collator(args: &Args) -> Result<&'static Collator> {
    let locale = args.units(0);
    let options = [args.int(1, 0), args.int(2, 3), args.int(3, 0), args.int(4, 0), args.int(5, 2)];
    let cache = COLLATORS.get();
    match cache.iter().rposition(|entry| entry.options == options && entry.locale == locale) {
        Some(index) if index + 1 == cache.len() => {}
        Some(index) => {
            let entry = cache.remove(index);
            cache.push(entry);
        }
        None => {
            let collator =
                Collator::try_new_unstable(&HostProvider.as_deserializing(), prefs(args)?, self::options(args))
                    .map_err(|_| DATA)?;
            if cache.len() == CAPACITY {
                cache.remove(0);
            }
            cache.push(Entry { locale: locale.to_vec(), options, collator });
        }
    }
    Ok(&cache[cache.len() - 1].collator)
}

fn compare(args: &Args) -> Result<f64> {
    let collator = collator(args)?;
    let ordering = collator.as_borrowed().compare_utf16(args.units(6), args.units(7));
    Ok(match ordering {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    })
}

/// Whether the host has collation `co` for the locale (the values of the
/// `co` key it supports; `standard` and `search` are never values).
fn has_collation(tag: &str, co: &str) -> bool {
    if co == "standard" || co == "search" {
        return false;
    }
    let (Ok(locale), Ok(attributes)) = (Locale::try_from_str(tag), DataMarkerAttributes::try_from_str(co)) else {
        return false;
    };
    let data_locale = DataLocale::from(&locale);
    let provider = HostProvider.as_deserializing();
    DataProvider::<CollationTailoringV1>::load(
        &provider,
        DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes_and_locale(attributes, &data_locale),
            ..Default::default()
        },
    )
    .is_ok()
}

/// The locale's default for ignorePunctuation (CLDR: alternate shifted).
fn default_ignore_punctuation(args: &Args) -> Result<bool> {
    let locale = Locale::try_from_str(&args.string(0)).map_err(|_| Error::Range("invalid locale"))?;
    let collator =
        Collator::try_new_unstable(&HostProvider.as_deserializing(), CollatorPreferences::from(&locale), CollatorOptions::default())
            .map_err(|_| DATA)?;
    Ok(collator.as_borrowed().resolved_options().alternate_handling == AlternateHandling::Shifted)
}
