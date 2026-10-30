//! Source ranges for `Function.prototype.toString`.
//!
//! The output carries no source text. Each source-defined function gets a
//! 12-byte descriptor in the module's data: the start and end of its text, in
//! UTF-16 code units of the script it came from, and the distance back to the
//! script's header, which names the script by a 64-bit hash and length. The
//! function's flag word (`Function.strict`, bits 4..31) holds the descriptor's
//! address, so a closure costs nothing at creation beyond a larger constant.
//! `Function.prototype.toString` asks the host for the text through the
//! `ferroscript:js` `script_source` import and builds the string then.
//!
//! One data entry per script holds the header and the descriptors of every
//! function and class in it. Entries do not depend on where they are placed,
//! and are not shared between scripts with different text.

use boa_ast::{
    function::{ClassDeclaration, ClassExpression, FunctionBody},
    visitor::{VisitWith, Visitor},
    Position, Script, Span,
};
use std::{collections::HashMap, ops::ControlFlow};
use tarnik_ast::WatModule;

/// The flag word keeps strictness in bits 0..3 (see `Function.strict`).
const ADDRESS_SHIFT: u32 = 4;
/// Descriptor addresses must fit the 28 bits above the flags.
const ADDRESS_LIMIT: usize = 1 << 28;
const HEADER_BYTES: usize = 16;
const DESCRIPTOR_BYTES: usize = 12;

/// Text to report that differs from the text that was parsed: `inserted` UTF-16
/// units were added at offset `at` of the parsed text. CreateDynamicFunction
/// compiles `(function (a\n) {\n})` but its functions print
/// `function anonymous(a\n) {\n}`; an anonymous function must not bind its
/// own name, so the name is only in the text that is shown.
#[derive(Clone, Copy)]
pub struct ShownSource<'a> {
    pub text: &'a str,
    pub at: u32,
    pub inserted: u32,
}

/// A script's identity for hosts: the FNV-1a hash of its UTF-16 code units and
/// its length in units. Hosts key the text they keep by this pair.
#[must_use]
pub fn script_identity(source: &str) -> (u64, u32) {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    let mut units = 0_u32;
    for unit in source.encode_utf16() {
        hash = (hash ^ u64::from(unit)).wrapping_mul(PRIME);
        units = units.wrapping_add(1);
    }
    (hash, units)
}

/// The descriptors of one script, by the source range the parser recorded.
pub(crate) struct FunctionSources {
    bits: HashMap<Span, i32>,
    /// The script's identity (hash, length in UTF-16 units).
    pub(crate) identity: (u64, u32),
}

impl FunctionSources {
    /// The flag bits that reference `span`'s descriptor, if it has one.
    pub(crate) fn bits(&self, span: Span) -> Option<i32> {
        self.bits.get(&span).copied()
    }
}

/// Every function body and class range in a script, in no particular order.
#[derive(Default)]
struct Collector {
    spans: Vec<Span>,
}

impl<'ast> Visitor<'ast> for Collector {
    type BreakTy = ();

    fn visit_function_body(&mut self, body: &'ast FunctionBody) -> ControlFlow<()> {
        self.spans.extend(body.source_span());
        body.visit_with(self)
    }

    fn visit_class_declaration(&mut self, class: &'ast ClassDeclaration) -> ControlFlow<()> {
        self.spans.extend(class.source_span());
        class.visit_with(self)
    }

    fn visit_class_expression(&mut self, class: &'ast ClassExpression) -> ControlFlow<()> {
        self.spans.extend(class.source_span());
        class.visit_with(self)
    }
}

/// Maps the parser's line and column positions to UTF-16 offsets. The lexer
/// counts columns in code points and ends a line at `\n`, `\r`, `\r\n`,
/// U+2028 or U+2029.
struct Offsets {
    /// The code point index at which each line starts.
    line_starts: Vec<u32>,
    /// Code point indices of characters outside the BMP, which take two units.
    astral: Vec<u32>,
}

impl Offsets {
    fn new(source: &str) -> Self {
        let mut line_starts = vec![0];
        let mut astral = Vec::new();
        let mut chars = source.chars().peekable();
        let mut index = 0_u32;
        while let Some(c) = chars.next() {
            if c.len_utf16() == 2 {
                astral.push(index);
            }
            index += 1;
            match c {
                '\r' => {
                    if chars.next_if_eq(&'\n').is_some() {
                        index += 1;
                    }
                    line_starts.push(index);
                }
                '\n' | '\u{2028}' | '\u{2029}' => line_starts.push(index),
                _ => {}
            }
        }
        Self { line_starts, astral }
    }

    /// The UTF-16 offset of a position.
    fn unit(&self, position: Position) -> u32 {
        let line = (position.line_number() as usize - 1).min(self.line_starts.len() - 1);
        let code_point = self.line_starts[line] + position.column_number() - 1;
        code_point + self.astral.partition_point(|&at| at < code_point) as u32
    }
}

/// Add the descriptor entry for the functions of `script`, which was parsed
/// from `source`. Returns nothing when the script has none.
pub(crate) fn prepare(
    module: &mut WatModule,
    script: &Script,
    source: &str,
    shown: Option<ShownSource<'_>>,
) -> Option<FunctionSources> {
    let mut collector = Collector::default();
    let _ = script.visit_with(&mut collector);
    let mut spans = collector.spans;
    if spans.is_empty() {
        return None;
    }
    let offsets = Offsets::new(source);
    let (hash, length) = script_identity(shown.map_or(source, |shown| shown.text));
    // Offsets past an insertion move with the text that follows it.
    let shift = |unit: u32| match shown {
        Some(shown) if unit >= shown.at => unit + shown.inserted,
        _ => unit,
    };
    // Order descriptors by position so that equal output has equal bytes, and
    // let functions with the same range share one.
    let mut ranges: Vec<(u32, u32, Span)> = spans
        .drain(..)
        .map(|span| {
            (
                shift(offsets.unit(span.start())),
                shift(offsets.unit(span.end())),
                span,
            )
        })
        .collect();
    ranges.sort_by_key(|&(start, end, _)| (start, end));
    ranges.dedup_by_key(|&mut (_, _, span)| span);

    let mut blob = Vec::with_capacity(HEADER_BYTES + DESCRIPTOR_BYTES * ranges.len());
    blob.extend_from_slice(&(hash as u32).to_le_bytes());
    blob.extend_from_slice(&((hash >> 32) as u32).to_le_bytes());
    blob.extend_from_slice(&length.to_le_bytes());
    blob.extend_from_slice(&0_u32.to_le_bytes());
    for (index, &(start, end, _)) in ranges.iter().enumerate() {
        blob.extend_from_slice(&start.min(length).to_le_bytes());
        blob.extend_from_slice(&end.min(length).to_le_bytes());
        // The header, from this descriptor.
        let back = (HEADER_BYTES + DESCRIPTOR_BYTES * index) as u32;
        blob.extend_from_slice(&back.to_le_bytes());
    }
    let (base, _) = module.add_data(blob);
    let bits = ranges
        .iter()
        .enumerate()
        .filter_map(|(index, &(_, _, span))| {
            let address = base + HEADER_BYTES + DESCRIPTOR_BYTES * index;
            (address < ADDRESS_LIMIT).then(|| (span, (address << ADDRESS_SHIFT) as i32))
        })
        .collect();
    Some(FunctionSources {
        bits,
        identity: (hash, length),
    })
}
