//! Generated CLDR supplement, carried by the host and requested by field.
//! No locale strings live in engine code. Each record borrows its immutable
//! provider buffer; strings are checked without allocating or decoding maps.
use crate::{Error, Result};
use icu_provider::{buf::BufferMarker, prelude::*};
use icu_locale_core::DataLocale;

pub(super) const UNIT: u32 = 0x46534e01;
pub(super) const PER: u32 = 0x46534e02;
pub(super) const COMPOSE: u32 = 0x46534e03;
pub(super) const RANGE: u32 = 0x46534e04;
pub(super) const SYMBOLS: u32 = 0x46534e05;
pub(super) const PERCENT: u32 = 0x46534e06;
pub(super) const UNITS: &[&str] = &["acre","bit","byte","celsius","centimeter","day","degree","fahrenheit","fluid-ounce","foot","gallon","gigabit","gigabyte","gram","hectare","hour","inch","kilobit","kilobyte","kilogram","kilometer","liter","megabit","megabyte","meter","microsecond","mile","mile-scandinavian","milliliter","millimeter","millisecond","minute","month","nanosecond","ounce","percent","petabyte","pound","second","stone","terabit","terabyte","week","yard","year"];
#[derive(Clone)]
pub(super) struct Record { bytes: DataPayload<BufferMarker>, pool: usize }
impl Record {
    pub(super) fn load(marker: u32, locale: &DataLocale, attr: &str) -> Option<Self> {
        let bytes = crate::provider::supplement(marker, locale, attr)?;
        let data = bytes.get();
        let fields = *data.first()? as usize;
        let strings = *data.get(1)? as usize;
        let offsets = 2 + fields;
        let pool = offsets + 2 * (strings + 1);
        let text = core::str::from_utf8(data.get(pool..)?).ok()?;
        let mut previous = 0;
        for i in 0..=strings {
            let at = offsets + 2 * i;
            let offset = u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize;
            if offset < previous || !text.is_char_boundary(offset) { return None; }
            previous = offset;
        }
        if previous != text.len() || data.get(2..offsets)?.iter().any(|&v| v != 255 && usize::from(v) >= strings) { return None; }
        Some(Self { bytes, pool })
    }
    pub(super) fn get(&self, field: usize) -> Option<&str> {
        let data = self.bytes.get();
        let count = *data.first()? as usize;
        if field >= count { return None; }
        let strings = *data.get(1)? as usize;
        let index = *data.get(2 + field)? as usize;
        if index >= strings { return None; }
        let offsets = 2 + count;
        let read = |i| -> Option<usize> { Some(u16::from_le_bytes(data.get(i..i + 2)?.try_into().ok()?) as usize) };
        let value = data.get(self.pool + read(offsets + index * 2)?..self.pool + read(offsets + (index + 1) * 2)?)?;
        // SAFETY: load validated the complete pool and every field boundary;
        // the shared payload is immutable for the record's lifetime.
        Some(unsafe { core::str::from_utf8_unchecked(value) })
    }
    pub(super) fn plural(&self, category: icu_plurals::PluralCategory) -> Result<&str> {
        use icu_plurals::PluralCategory::*;
        self.get(match category { Zero => 0, One => 1, Two => 2, Few => 3, Many => 4, Other => 5 }).or_else(|| self.get(5)).ok_or(Error::Range("missing CLDR unit pattern"))
    }
}

/// Number metadata has a separate bounded cache. Unit-free scalar decimal
/// and currency formatting never calls this path.
pub(super) fn exact_for_locale(marker: u32, locale: &icu_locale_core::Locale) -> Option<Record> {
    let data_locale = DataLocale::from(locale);
    let prefs = icu_decimal::DecimalFormatterPreferences::from(locale);
    match prefs.nu_id(&data_locale) {
        Some(id) => Record::load(marker, &data_locale, id.marker_attributes.as_str()),
        None => Record::load(marker, &data_locale, ""),
    }
}
pub(super) fn for_locale(marker: u32, locale: &icu_locale_core::Locale) -> Option<Record> {
    let data_locale = DataLocale::from(locale);
    let prefs = icu_decimal::DecimalFormatterPreferences::from(locale);
    prefs.nu_id(&data_locale).and_then(|id| Record::load(marker, &data_locale, id.marker_attributes.as_str()))
        .or_else(|| Record::load(marker, &data_locale, ""))
}
pub(super) struct Symbols { key: alloc::string::String, record: Record, exact: bool }
impl Symbols {
    pub(super) fn get(&self, field: usize) -> Option<&str> {
        // The JSON release omits some non-default numbering-system symbol
        // sets. Keep the existing scientific fallback for those pairs.
        if field == 1 && !self.exact { Some("E") } else { self.record.get(field) }
    }
}
static SYMBOL_CACHE: crate::Global<alloc::vec::Vec<Symbols>> = crate::Global::new(alloc::vec::Vec::new());
pub(super) fn symbols(locale: &icu_locale_core::Locale, tag: &str) -> Result<&'static Symbols> {
    let cache = SYMBOL_CACHE.get();
    let i = match cache.iter().position(|e| e.key == tag) {
        Some(i) => i,
        None => {
            let exact_record = exact_for_locale(SYMBOLS, locale);
            let exact = exact_record.is_some();
            let record = exact_record.or_else(|| Record::load(SYMBOLS, &DataLocale::from(locale), "")).ok_or(Error::Range("missing CLDR numeric symbols"))?;
            if cache.len() == 16 { cache.remove(0); }
            cache.push(Symbols { key: tag.into(), record, exact });cache.len()-1
        }
    };
    Ok(&cache[i])
}
