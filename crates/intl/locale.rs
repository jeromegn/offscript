//! Locale operations: the host's locale services (host.rs) and the
//! numbering-system queries that need payloads.

use crate::host::{self, locale_op};
use crate::provider::HostProvider;
use crate::{Args, Error, Result, Value};
use alloc::string::String;
use icu_decimal::provider::{DecimalDigitsV1, DecimalSymbolsV1};
use icu_locale_core::Locale;
use icu_provider::buf::AsDeserializingBufferProvider;
use icu_provider::prelude::*;

pub(crate) const CANONICALIZE: u32 = 1;
pub(crate) const DEFAULT_LOCALE: u32 = 2;
pub(crate) const BEST_AVAILABLE: u32 = 3;
pub(crate) const NUMBERING_SYSTEM_SUPPORTED: u32 = 4;
pub(crate) const DEFAULT_NUMBERING_SYSTEM: u32 = 5;
pub(crate) const MAXIMIZE: u32 = 6;
pub(crate) const MINIMIZE: u32 = 7;
pub(crate) const TIME_ZONE: u32 = 8;
pub(crate) const TIME_ZONE_OFFSET: u32 = 9;

pub(crate) fn call(op: u32, args: &Args) -> Result<Value> {
    match op {
        CANONICALIZE => locale_op(host::CANONICALIZE, &args.string(0))
            .map(Value::Text)
            .ok_or(Error::Range("Incorrect locale information provided")),
        DEFAULT_LOCALE => Ok(locale_op(host::DEFAULT_LOCALE, "").map_or(Value::Undefined, Value::Text)),
        BEST_AVAILABLE => Ok(locale_op(host::BEST_AVAILABLE, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        MAXIMIZE => Ok(locale_op(host::MAXIMIZE, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        MINIMIZE => Ok(locale_op(host::MINIMIZE, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        TIME_ZONE => Ok(locale_op(host::TIME_ZONE, &args.string(0)).map_or(Value::Undefined, Value::Text)),
        TIME_ZONE_OFFSET => {
            let mut input = args.string(0);
            input.push('\x1e');
            input.push_str(&args.string(1));
            Ok(locale_op(host::TIME_ZONE_OFFSET, &input).map_or(Value::Undefined, Value::Text))
        }
        NUMBERING_SYSTEM_SUPPORTED => Ok(Value::Boolean(digits_exist(&args.string(0)))),
        DEFAULT_NUMBERING_SYSTEM => default_numbering_system(&args.string(0)),
        _ => Err(Error::Type("unknown locale operation")),
    }
}

/// Whether the host has digits for numbering system `nu`: the numbering
/// systems Intl.NumberFormat supports.
fn digits_exist(nu: &str) -> bool {
    let Ok(attributes) = DataMarkerAttributes::try_from_str(nu) else {
        return false;
    };
    let provider = HostProvider.as_deserializing();
    DataProvider::<DecimalDigitsV1>::load(
        &provider,
        DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes(attributes),
            ..Default::default()
        },
    )
    .is_ok()
}

/// The locale's default numbering system (its number symbols' system).
fn default_numbering_system(tag: &str) -> Result<Value> {
    let locale = Locale::try_from_str(tag).map_err(|_| Error::Range("invalid locale"))?;
    let data_locale = DataLocale::from(&locale);
    let provider = HostProvider.as_deserializing();
    let response = DataProvider::<DecimalSymbolsV1>::load(
        &provider,
        DataRequest { id: DataIdentifierBorrowed::for_locale(&data_locale), ..Default::default() },
    )
    .map_err(|_| Error::Range("Intl data is missing for this locale"))?;
    Ok(Value::Text(String::from(response.payload.get().numsys())))
}
