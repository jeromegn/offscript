//! UTF-16 segmentation over already-carried ICU4X data. Inputs live only for
//! this call; Segments objects own their immutable boundaries on the JS side.
use crate::provider::HostProvider;
use crate::{Args, Error, Global, Result, Value};
use alloc::{rc::Rc, string::String, vec::Vec};
use core::fmt::Write;
use icu_locale_core::Locale;
use icu_provider::{buf::AsDeserializingBufferProvider, prelude::*};
use icu_segmenter::options::{SentenceBreakOptions, WordBreakOptions};
use icu_segmenter::provider::SegmenterBreakWordV1;
use icu_segmenter::{GraphemeClusterSegmenter, SentenceSegmenter, WordSegmenter};
enum Formatter {
    Grapheme(GraphemeClusterSegmenter),
    Word(WordSegmenter, DataPayload<SegmenterBreakWordV1>),
    Sentence(SentenceSegmenter),
}
struct Entry {
    id: i32,
    locale: Vec<u16>,
    kind: i32,
    formatter: Rc<Formatter>,
}
static ENTRIES: Global<Vec<Entry>> = Global::new(Vec::new());
const DATA: Error = Error::Range("Intl segmentation data is missing for this locale");
fn formatter(args: &Args) -> Result<&'static Formatter> {
    let id = args.int(1, 0);
    let kind = args.int(2, 0);
    let cache = ENTRIES.get();
    let index = match cache
        .iter()
        .position(|e| e.id == id && e.kind == kind && e.locale == args.units(0))
    {
        Some(i) => i,
        None => {
            let locale = Locale::try_from_str(&args.string(0)).map_err(|_| DATA)?;
            let provider = HostProvider.as_deserializing();
            let shared = cache
                .iter()
                .find(|e| e.kind == kind && e.locale == args.units(0))
                .map(|e| e.formatter.clone());
            let formatter = if let Some(shared) = shared {
                shared
            } else {
                Rc::new(match kind {
                    1 => {
                        let mut options = WordBreakOptions::default();
                        options.content_locale = Some(&locale.id);
                        let word = if crate::host::locale_op(11, "").as_deref() == Some("true") {
                            WordSegmenter::try_new_dictionary_unstable(&provider, options)
                        } else {
                            WordSegmenter::try_new_for_non_complex_scripts_unstable(
                                &provider, options,
                            )
                        };
                        Formatter::Word(
                            word.map_err(|_| DATA)?,
                            DataProvider::<SegmenterBreakWordV1>::load(
                                &provider,
                                Default::default(),
                            )
                            .map_err(|_| DATA)?
                            .payload,
                        )
                    }
                    2 => {
                        let mut options = SentenceBreakOptions::default();
                        options.content_locale = Some(&locale.id);
                        Formatter::Sentence(
                            SentenceSegmenter::try_new_unstable(&provider, options)
                                .map_err(|_| DATA)?,
                        )
                    }
                    _ => Formatter::Grapheme(
                        GraphemeClusterSegmenter::try_new_unstable(&provider).map_err(|_| DATA)?,
                    ),
                })
            };
            if cache.len() == 16 {
                cache.remove(0);
            }
            cache.push(Entry {
                id,
                locale: args.units(0).to_vec(),
                kind,
                formatter,
            });
            cache.len() - 1
        }
    };
    Ok(cache[index].formatter.as_ref())
}
pub(crate) fn call(_op: u32, args: &Args) -> Result<Value> {
    let formatter = formatter(args)?;
    let input = args.units(3);
    let mut result = String::new();
    let mut add = |end: usize, word: bool| {
        if end != 0 {
            if !result.is_empty() {
                result.push(',');
            }
            let _ = write!(result, "{},{}", end, u8::from(word));
        }
    };
    match formatter {
        Formatter::Grapheme(f) => {
            for end in f.as_borrowed().segment_utf16(input) {
                add(end, false);
            }
        }
        Formatter::Sentence(f) => {
            for end in f.as_borrowed().segment_utf16(input) {
                add(end, false);
            }
        }
        Formatter::Word(f, data) => {
            let mut start = 0;
            for (end, kind) in f.as_borrowed().segment_utf16(input).iter_with_word_type() {
                // ICU4X V1 reports the final code point's status, losing the
                // letter/number status when a word ends in Extend. Determine
                // the segment's status from the same carried Unicode table.
                let word = kind.is_word_like()
                    || char::decode_utf16(input[start..end].iter().copied())
                        .filter_map(core::result::Result::ok)
                        .any(|c| {
                            let property = data.get().property_table.get32(c as u32);
                            property
                                .checked_sub(1)
                                .and_then(|i| data.get().rule_status_table.get(i as usize))
                                .is_some_and(|v| v != 0)
                        });
                add(end, word);
                start = end;
            }
        }
    }
    Ok(Value::Text(result))
}
