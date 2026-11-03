//! Ferroscript: start predicates over UTF-16 code units.
//!
//! The UTF-16 executor cannot use the byte-oriented start predicates, so it
//! tried a match at every position. This computes, from the IR, what the
//! first code unit of any match must be: a literal prefix or a set of code
//! units. A position whose unit cannot start a match is skipped without
//! entering the backtracker. The predicate is only a necessary condition;
//! the backtracker still decides every candidate.
//!
//! A pattern that can match the empty string usually has no predicate, but
//! when its empty matches and some of its alternatives are tied to `^` or
//! `$` (without the m flag), as in `/^\s*|\s*$/`, a match can only begin at
//! the input's start, at its end, or at a unit of the other alternatives'
//! first units.
use crate::codepointset::{CodePointSet, Interval};
use crate::ir::{AnchorType, Node};
#[cfg(not(feature = "std"))]
use alloc::{boxed::Box, vec::Vec};

/// Units of a literal prefix kept for the search; longer prefixes are
/// truncated, which keeps the predicate a necessary condition.
const MAX_LITERAL_UNITS: usize = 16;

/// Where a match may begin: at a position that `kind` accepts, at the
/// input's start when `first` accepts it, or at its end when `at_end`.
#[derive(Debug, Clone)]
pub struct UnitPredicate {
    kind: UnitKind,
    /// The test at the input's start when it differs from `kind`: joined
    /// with what the matches that can only begin there (behind `^`) begin
    /// with.
    first: Option<UnitKind>,
    at_end: bool,
}

/// The first code unit of a match, or its first units.
#[derive(Debug, Clone)]
enum UnitKind {
    /// No constraint: every position.
    Arbitrary,
    /// No position (beyond the predicate's start and end).
    Never,
    /// A match begins with these units (at least one).
    Literal(Box<[u16]>),
    /// A match begins with a unit in this set.
    Set(Box<UnitSet>),
}

/// A set of code units: a bitmap of the units below 256 and sorted, disjoint
/// ranges of the others.
#[derive(Debug, Clone)]
pub struct UnitSet {
    low: [u32; 8],
    high: Box<[(u16, u16)]>,
}

impl UnitSet {
    fn new(units: &CodePointSet) -> UnitSet {
        let mut low = [0u32; 8];
        let mut high = Vec::new();
        for iv in units.intervals() {
            let (first, last) = (iv.first, iv.last.min(0xFFFF));
            if first > last {
                continue;
            }
            for unit in first..=last.min(255) {
                low[(unit >> 5) as usize] |= 1 << (unit & 31);
            }
            if last >= 256 {
                high.push((first.max(256) as u16, last as u16));
            }
        }
        UnitSet { low, high: high.into_boxed_slice() }
    }

    #[inline(always)]
    pub fn contains(&self, unit: u16) -> bool {
        if unit < 256 {
            return self.low[(unit >> 5) as usize] & (1 << (unit & 31)) != 0;
        }
        self.contains_high(unit)
    }

    #[inline(never)]
    fn contains_high(&self, unit: u16) -> bool {
        self.high.iter().any(|&(first, last)| first <= unit && unit <= last)
    }
}

/// What the non-empty matches of a node begin with.
#[derive(Clone)]
enum Start {
    /// The node has no non-empty match (it is zero-width or always fails).
    Nothing,
    /// No constraint.
    Any,
    /// Every non-empty match begins with these units; `exact` when the node
    /// matches exactly these units and nothing else.
    Seq(Vec<u16>, bool),
    /// Every non-empty match begins with a unit in this set.
    Set(CodePointSet),
}

/// Where a node can match the empty string, as bits: only at the input's
/// start (`^` without m), only at its end (`$` without m), or anywhere.
const EMPTY_AT_START: u8 = 1;
const EMPTY_AT_END: u8 = 2;
const EMPTY_ANY: u8 = 4;

/// The positions where both a prefix and the next node can be empty.
fn empty_and(a: u8, b: u8) -> u8 {
    if a & EMPTY_ANY != 0 {
        return b;
    }
    if b & EMPTY_ANY != 0 || a == 0 || b == 0 {
        return if b == 0 { 0 } else { a };
    }
    // Both the start and the end: an empty input, at position 0.
    if a & b == 0 { EMPTY_AT_START } else { a & b }
}

/// The positions where either of two alternatives can be empty.
fn empty_or(a: u8, b: u8) -> u8 {
    if (a | b) & EMPTY_ANY != 0 { EMPTY_ANY } else { a | b }
}

struct First {
    /// What the non-empty matches begin with.
    start: Start,
    /// What the non-empty matches that can only begin at the input's start
    /// (behind `^`) begin with.
    start0: Start,
    /// Where the node can match the empty string (EMPTY_* bits; 0: nowhere).
    empty: u8,
    /// Whether every match of the node is empty (an assertion).
    zero_width: bool,
}

impl First {
    fn new(start: Start, nullable: bool) -> First {
        First { start, start0: Start::Nothing, empty: if nullable { EMPTY_ANY } else { 0 }, zero_width: false }
    }

    fn zero_width(empty: u8) -> First {
        First { start: Start::Nothing, start0: Start::Nothing, empty, zero_width: true }
    }
}

/// The code units of a character as the executor reads it: without u or v a
/// pattern is a sequence of code units; with them a supplementary code point
/// is a surrogate pair.
fn char_units(c: u32, out: &mut Vec<u16>) {
    if c > 0xFFFF {
        let c = c - 0x10000;
        out.push(0xD800 | (c >> 10) as u16);
        out.push(0xDC00 | (c & 0x3FF) as u16);
    } else {
        out.push(c as u16);
    }
}

/// The set of first units of the code points in `cps`.
fn first_units(cps: &CodePointSet) -> CodePointSet {
    let mut units = CodePointSet::new();
    for iv in cps.intervals() {
        if iv.first <= 0xFFFF {
            units.add(Interval::new(iv.first, iv.last.min(0xFFFF)));
        }
        if iv.last > 0xFFFF {
            let first = iv.first.max(0x10000) - 0x10000;
            let last = iv.last - 0x10000;
            units.add(Interval::new(0xD800 | (first >> 10), 0xD800 | (last >> 10)));
        }
    }
    units
}

fn set_of(start: Start) -> Option<CodePointSet> {
    match start {
        Start::Nothing => Some(CodePointSet::new()),
        Start::Any => None,
        Start::Seq(units, _) => {
            let mut set = CodePointSet::new();
            set.add_one(u32::from(units[0]));
            Some(set)
        }
        Start::Set(set) => Some(set),
    }
}

/// The disjunction of two starts.
fn union(x: Start, y: Start) -> Start {
    match (x, y) {
        (Start::Nothing, other) | (other, Start::Nothing) => match other {
            Start::Seq(units, _) => Start::Seq(units, false),
            other => other,
        },
        (Start::Any, _) | (_, Start::Any) => Start::Any,
        (Start::Seq(a, _), Start::Seq(b, _)) => {
            let shared = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
            if shared > 0 {
                Start::Seq(a[..shared].to_vec(), false)
            } else {
                union(Start::Set(set_of(Start::Seq(a, false)).unwrap()), Start::Seq(b, false))
            }
        }
        (x, y) => {
            let mut set = set_of(x).unwrap();
            set.add_set(set_of(y).unwrap());
            Start::Set(set)
        }
    }
}

fn first(node: &Node) -> First {
    match node {
        Node::Empty | Node::Goal => First::zero_width(EMPTY_ANY),
        Node::Anchor { anchor_type, multiline: false } => First::zero_width(match anchor_type {
            AnchorType::StartOfLine => EMPTY_AT_START,
            AnchorType::EndOfLine => EMPTY_AT_END,
        }),
        Node::Anchor { .. } | Node::WordBoundary { .. } | Node::LookaroundAssertion { .. } => {
            First::zero_width(EMPTY_ANY)
        }
        Node::Char { c } => {
            let mut units = Vec::new();
            char_units(*c, &mut units);
            First::new(Start::Seq(units, true), false)
        }
        Node::CharSet(chars) => {
            let mut cps = CodePointSet::new();
            for &c in chars {
                cps.add_one(c);
            }
            First::new(Start::Set(first_units(&cps)), false)
        }
        Node::Bracket(bc) => {
            let inverted;
            let cps = if bc.invert {
                inverted = bc.cps.inverted();
                &inverted
            } else {
                &bc.cps
            };
            First::new(Start::Set(first_units(cps)), false)
        }
        Node::MatchAny | Node::MatchAnyExceptLineTerminator => First::new(Start::Any, false),
        // Byte nodes only exist without the utf16 feature.
        Node::ByteSequence(..) | Node::ByteSet(..) | Node::BackRef { .. } | Node::StringSet { .. } => {
            First::new(Start::Any, true)
        }
        Node::CaptureGroup { contents, .. } => first(contents),
        Node::Cat(nodes) => {
            // While every child so far consumes exactly `prefix` (literals
            // and assertions that hold anywhere), extend it. Then the
            // children contribute their starts, at the positions where the
            // children before them can all be empty, up to the first child
            // that cannot be empty there.
            let mut prefix: Vec<u16> = Vec::new();
            let mut rest = nodes.iter();
            let mut pending = None;
            for node in rest.by_ref() {
                let next = first(node);
                if next.zero_width && next.empty == EMPTY_ANY {
                    continue;
                }
                if let (Start::Seq(units, child_exact), 0, Start::Nothing) = (&next.start, next.empty, &next.start0) {
                    prefix.extend_from_slice(units);
                    if *child_exact {
                        continue;
                    }
                    return First::new(Start::Seq(prefix, false), false);
                }
                if !prefix.is_empty() {
                    return First::new(Start::Seq(prefix, false), false);
                }
                pending = Some(next);
                break;
            }
            let Some(next) = pending else {
                if prefix.is_empty() {
                    return First::zero_width(EMPTY_ANY);
                }
                return First::new(Start::Seq(prefix, true), false);
            };
            let mut start = Start::Nothing;
            let mut start0 = Start::Nothing;
            let mut empty = EMPTY_ANY;
            let mut zero_width = true;
            let mut next = Some(next);
            loop {
                let child = match next.take() {
                    Some(child) => child,
                    None => match rest.next() {
                        Some(node) => first(node),
                        None => break,
                    },
                };
                zero_width &= child.zero_width;
                if empty & EMPTY_ANY != 0 {
                    start = union(start, child.start);
                    start0 = union(start0, child.start0);
                } else if empty & EMPTY_AT_START != 0 {
                    // Everything before can only be empty at the start.
                    start0 = union(start0, union(child.start, child.start0));
                }
                empty = empty_and(empty, child.empty);
                if empty == 0 {
                    break;
                }
            }
            First { start, start0, empty, zero_width }
        }
        Node::Alt(left, right) => {
            // The parser nests alternatives to the right (`make_alt`), so a
            // pattern's alternative count would be this function's recursion
            // depth: about 2,000 alternatives overflowed the engine's 256 KiB
            // shadow stack. Walk that chain in a loop instead. Combining is
            // associative (a common literal prefix, or the union of first
            // units), so folding left to right gives the same start.
            let mut found = first(left);
            let mut rest: &Node = right;
            loop {
                let (alternative, next) = match rest {
                    Node::Alt(left, right) => (left.as_ref(), Some(right.as_ref())),
                    other => (other, None),
                };
                let alternative = first(alternative);
                found = First {
                    start: union(found.start, alternative.start),
                    start0: union(found.start0, alternative.start0),
                    empty: empty_or(found.empty, alternative.empty),
                    zero_width: found.zero_width && alternative.zero_width,
                };
                match next {
                    Some(next) => rest = next,
                    None => return found,
                }
            }
        }
        Node::Loop { loopee, quant, .. } | Node::Loop1CharBody { loopee, quant } => {
            if quant.max == Some(0) {
                return First::zero_width(EMPTY_ANY);
            }
            let body = first(loopee);
            let inexact = |start| match start {
                Start::Seq(units, _) => Start::Seq(units, false),
                other => other,
            };
            let empty = if quant.min == 0 { EMPTY_ANY } else { body.empty };
            First { start: inexact(body.start), start0: inexact(body.start0), empty, zero_width: body.zero_width }
        }
    }
}

/// The predicate of a pattern, given its top-level node.
pub fn predicate_for_node(node: &Node) -> UnitPredicate {
    let found = first(node);
    if found.empty & EMPTY_ANY != 0 {
        return UnitPredicate { kind: UnitKind::Arbitrary, first: None, at_end: false };
    }
    let first = if found.empty & EMPTY_AT_START != 0 {
        Some(UnitKind::Arbitrary)
    } else if matches!(found.start0, Start::Nothing) {
        None
    } else {
        Some(unit_kind(union(found.start.clone(), found.start0)))
    };
    UnitPredicate { kind: unit_kind(found.start), first, at_end: found.empty & EMPTY_AT_END != 0 }
}

fn unit_kind(start: Start) -> UnitKind {
    match start {
        Start::Nothing => UnitKind::Never,
        Start::Any => UnitKind::Arbitrary,
        Start::Seq(mut units, _) => {
            units.truncate(MAX_LITERAL_UNITS);
            UnitKind::Literal(units.into_boxed_slice())
        }
        Start::Set(set) => {
            if set.intervals() == [Interval::new(0, 0xFFFF)] {
                UnitKind::Arbitrary
            } else {
                UnitKind::Set(Box::new(UnitSet::new(&set)))
            }
        }
    }
}

impl UnitKind {
    /// Whether a match may begin at `at`, a position below the input's end.
    #[inline]
    fn accepts(&self, hay: &[u16], at: usize) -> bool {
        match self {
            UnitKind::Arbitrary => true,
            UnitKind::Never => false,
            UnitKind::Literal(units) => hay.get(at..).is_some_and(|rest| rest.starts_with(units)),
            UnitKind::Set(set) => hay.get(at).is_some_and(|&unit| set.contains(unit)),
        }
    }
}

/// The index of the first unit of `set` in `hay[from..]`.
#[inline]
fn find_in_set(set: &UnitSet, hay: &[u16], from: usize) -> Option<usize> {
    (from..hay.len()).find(|&at| set.contains(hay[at]))
}

/// The index of the first unit equal to `needle` in `hay[from..]`, four
/// units at a time.
#[inline]
pub fn find_unit(hay: &[u16], from: usize, needle: u16) -> Option<usize> {
    const LANES: u64 = 0x0001_0001_0001_0001;
    const HIGH: u64 = 0x8000_8000_8000_8000;
    let pattern = u64::from(needle) * LANES;
    let mut i = from;
    while i + 4 <= hay.len() {
        let word = u64::from(hay[i])
            | u64::from(hay[i + 1]) << 16
            | u64::from(hay[i + 2]) << 32
            | u64::from(hay[i + 3]) << 48;
        let x = word ^ pattern;
        // The lowest lane that is zero sets its high bit; a borrow can only
        // set bits in lanes above a zero one.
        let zero = x.wrapping_sub(LANES) & !x & HIGH;
        if zero != 0 {
            return Some(i + (zero.trailing_zeros() / 16) as usize);
        }
        i += 4;
    }
    while i < hay.len() {
        if hay[i] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

impl UnitPredicate {
    /// The first index at or after `from` (at most `hay.len()`) where a match
    /// may begin, or None. `unicode`: positions inside a surrogate pair that
    /// begins at or after `from` are not code point boundaries.
    #[inline]
    pub fn next_candidate(&self, hay: &[u16], from: usize, unicode: bool) -> Option<usize> {
        if from == 0 {
            if let Some(first) = &self.first {
                if first.accepts(hay, 0) {
                    return Some(0);
                }
            }
        }
        let mut i = from;
        loop {
            let found = match &self.kind {
                UnitKind::Arbitrary => return if i <= hay.len() { Some(i) } else { None },
                UnitKind::Never => None,
                UnitKind::Literal(units) => {
                    let mut at = i;
                    loop {
                        match find_unit(hay, at, units[0]) {
                            Some(found) if hay[found..].starts_with(units) => break Some(found),
                            Some(found) => at = found + 1,
                            None => break None,
                        }
                    }
                }
                UnitKind::Set(set) => find_in_set(set, hay, i),
            };
            let Some(found) = found else {
                return if self.at_end && from <= hay.len() { Some(hay.len()) } else { None };
            };
            if unicode
                && found > from
                && (0xDC00..=0xDFFF).contains(&hay[found])
                && (0xD800..=0xDBFF).contains(&hay[found - 1])
            {
                i = found + 1;
                continue;
            }
            return Some(found);
        }
    }

    /// Whether a match may begin at `at`.
    #[inline]
    pub fn may_start_at(&self, hay: &[u16], at: usize) -> bool {
        if self.at_end && at == hay.len() {
            return true;
        }
        match &self.first {
            Some(first) if at == 0 => first.accepts(hay, 0),
            _ => self.kind.accepts(hay, at),
        }
    }
}
