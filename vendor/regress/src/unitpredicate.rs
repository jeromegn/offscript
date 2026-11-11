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

/// Units at fixed offsets from a match's start, valid at every position but
/// the input's start: every match there has at least `len` units, and its
/// unit at each listed offset is in that offset's set. The search scans for
/// `scan`'s set (the rarest) and checks the others at each hit.
#[derive(Debug, Clone)]
struct Ahead {
    len: usize,
    scan: (usize, AheadSet),
    checks: Box<[(usize, AheadSet)]>,
}

#[derive(Debug, Clone)]
enum AheadSet {
    Unit(u16),
    Set(UnitSet),
}

impl AheadSet {
    #[inline(always)]
    fn contains(&self, unit: u16) -> bool {
        match self {
            AheadSet::Unit(u) => unit == *u,
            AheadSet::Set(set) => set.contains(unit),
        }
    }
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
    /// Away from the input's start (`first` then tests the start), the
    /// units at several offsets from a match's start.
    Ahead(Box<Ahead>),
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

    /// Units below 256 plus 64 per range above (as `ASet::score`).
    fn score(&self) -> usize {
        self.low.iter().map(|w| w.count_ones() as usize).sum::<usize>() + 64 * self.high.len()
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

/// The predicate of a pattern, given its top-level node; `unicode` with the
/// u or v flag (a character may then be two units).
pub fn predicate_for_node(node: &Node, unicode: bool) -> UnitPredicate {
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
    let at_end = found.empty & EMPTY_AT_END != 0;
    let kind = unit_kind(found.start);
    // Prefer the lookahead when it scans for a rarer set than the first
    // unit's, or for as rare a one with more offsets to check, but never over
    // a literal prefix (which it would only repeat). The start is then tested
    // by `first`, which is `kind` unless already sharper.
    let sharper = match &kind {
        _ if at_end => None,
        UnitKind::Arbitrary => ahead_for_node(node, unicode),
        UnitKind::Set(set) => ahead_for_node(node, unicode).filter(|ahead| {
            let (scan, kind) = (ahead.scan_score(), set.score());
            scan < kind || (scan <= kind && !ahead.checks.is_empty())
        }),
        _ => None,
    };
    if let Some(ahead) = sharper {
        let first = Some(first.unwrap_or(kind));
        return UnitPredicate { kind: UnitKind::Ahead(ahead), first, at_end };
    }
    UnitPredicate { kind, first, at_end }
}

/// Offsets ahead of a candidate that the lookahead analysis examines.
const AHEAD: usize = 8;
/// Nesting below which the analysis gives up (no constraint), so that its
/// recursion stays far from the engine's stack limit.
const AHEAD_DEPTH: usize = 64;
/// High ranges kept per analysis set; more are merged into their hull.
const AHEAD_RANGES: usize = 12;
/// The minimum length of a node that cannot match away from the input's
/// start (it passes `^` without the m flag).
const NEVER: usize = usize::MAX;

/// A set of code units in the analysis: a bitmap below 256 and sorted,
/// disjoint ranges above.
#[derive(Clone, PartialEq)]
struct ASet {
    low: [u64; 4],
    high: Vec<(u16, u16)>,
}

impl ASet {
    fn empty() -> ASet {
        ASet { low: [0; 4], high: Vec::new() }
    }

    fn full() -> ASet {
        ASet { low: [!0; 4], high: Vec::from([(256, 0xFFFF)]) }
    }

    fn is_full(&self) -> bool {
        *self == ASet::full()
    }

    fn add_range(&mut self, first: u32, last: u32) {
        let last = last.min(0xFFFF);
        if first > last {
            return;
        }
        let mut unit = first;
        while unit <= last.min(255) {
            self.low[(unit >> 6) as usize] |= 1 << (unit & 63);
            unit += 1;
        }
        if last >= 256 {
            self.add_high(first.max(256) as u16, last as u16);
        }
    }

    fn add_high(&mut self, first: u16, last: u16) {
        let at = self.high.iter().position(|range| range.0 > first).unwrap_or(self.high.len());
        self.high.insert(at, (first, last));
        let mut merged: Vec<(u16, u16)> = Vec::with_capacity(self.high.len());
        for &(first, last) in &self.high {
            match merged.last_mut() {
                Some(prev) if u32::from(first) <= u32::from(prev.1) + 1 => prev.1 = prev.1.max(last),
                _ => merged.push((first, last)),
            }
        }
        if merged.len() > AHEAD_RANGES {
            let hull = (merged[0].0, merged.iter().map(|r| r.1).max().unwrap());
            merged = Vec::from([hull]);
        }
        self.high = merged;
    }

    fn union_with(&mut self, other: &ASet) {
        for (word, add) in self.low.iter_mut().zip(other.low.iter()) {
            *word |= add;
        }
        for &(first, last) in &other.high {
            self.add_high(first, last);
        }
    }

    /// How many units below 256 the set holds, plus 64 per range above:
    /// lower is rarer.
    fn score(&self) -> usize {
        self.low.iter().map(|w| w.count_ones() as usize).sum::<usize>() + 64 * self.high.len()
    }

    fn to_ahead_set(&self) -> AheadSet {
        let low_count: u32 = self.low.iter().map(|w| w.count_ones()).sum();
        if self.high.is_empty() && low_count == 1 {
            let word = self.low.iter().position(|&w| w != 0).unwrap();
            return AheadSet::Unit((word * 64) as u16 + self.low[word].trailing_zeros() as u16);
        }
        if self.low == [0; 4] && self.high.len() == 1 && self.high[0].0 == self.high[0].1 {
            return AheadSet::Unit(self.high[0].0);
        }
        let mut low = [0u32; 8];
        for (index, word) in self.low.iter().enumerate() {
            low[2 * index] = *word as u32;
            low[2 * index + 1] = (*word >> 32) as u32;
        }
        AheadSet::Set(UnitSet { low, high: self.high.clone().into_boxed_slice() })
    }
}

/// What a node's matches away from the input's start look like: their
/// length in units (`min` is NEVER when there are none) and, for each offset
/// below AHEAD, the units at that offset of the matches longer than it.
#[derive(Clone)]
struct Look {
    min: usize,
    max: Option<usize>,
    sets: Vec<ASet>,
}

impl Look {
    fn with(min: usize, max: Option<usize>, fill: ASet) -> Look {
        Look { min, max, sets: (0..AHEAD).map(|_| fill.clone()).collect() }
    }

    /// Zero-width: assertions, lookarounds, the empty node.
    fn zero() -> Look {
        Look::with(0, Some(0), ASet::empty())
    }

    fn never() -> Look {
        Look::with(NEVER, Some(0), ASet::empty())
    }

    /// Anything, of any length.
    fn unknown() -> Look {
        Look::with(0, None, ASet::full())
    }

    /// One character of `cps`: one unit, or in Unicode mode two for a
    /// supplementary code point.
    fn class(cps: &CodePointSet, unicode: bool) -> Look {
        let mut look = Look::with(NEVER, Some(0), ASet::empty());
        for iv in cps.intervals() {
            if iv.first <= 0xFFFF {
                look.sets[0].add_range(iv.first, iv.last.min(0xFFFF));
                look.min = look.min.min(1);
                look.max = look.max.max(Some(1));
            }
            if unicode && iv.last > 0xFFFF {
                let first = iv.first.max(0x10000) - 0x10000;
                let last = iv.last - 0x10000;
                look.sets[0].add_range(0xD800 | (first >> 10), 0xD800 | (last >> 10));
                look.sets[1].add_range(0xDC00, 0xDFFF);
                look.min = look.min.min(2);
                look.max = Some(2);
            }
        }
        look
    }

    fn cat(a: &Look, b: &Look) -> Look {
        if a.min == NEVER || b.min == NEVER {
            return Look::never();
        }
        let max = match (a.max, b.max) {
            (Some(x), Some(y)) => Some(x.saturating_add(y)),
            _ => None,
        };
        let mut sets = a.sets.clone();
        for (j, set) in sets.iter_mut().enumerate() {
            let longest = a.max.map_or(j, |max| max.min(j));
            if a.min > longest {
                continue;
            }
            for len in a.min..=longest {
                set.union_with(&b.sets[j - len]);
            }
        }
        Look { min: a.min.saturating_add(b.min), max, sets }
    }

    fn alt(a: &Look, b: &Look) -> Look {
        if a.min == NEVER {
            return b.clone();
        }
        if b.min == NEVER {
            return a.clone();
        }
        let mut sets = a.sets.clone();
        for (set, other) in sets.iter_mut().zip(b.sets.iter()) {
            set.union_with(other);
        }
        let max = match (a.max, b.max) {
            (Some(x), Some(y)) => Some(x.max(y)),
            _ => None,
        };
        Look { min: a.min.min(b.min), max, sets }
    }
}

fn look(node: &Node, unicode: bool, depth: usize) -> Look {
    if depth > AHEAD_DEPTH {
        return Look::unknown();
    }
    let line_terminators = || {
        let mut cps = CodePointSet::new();
        for c in [0x0A, 0x0D, 0x2028, 0x2029] {
            cps.add_one(c);
        }
        cps.inverted()
    };
    match node {
        Node::Empty | Node::Goal | Node::WordBoundary { .. } | Node::LookaroundAssertion { .. } => Look::zero(),
        // Away from the input's start `^` without m never holds.
        Node::Anchor { anchor_type: AnchorType::StartOfLine, multiline: false } => Look::never(),
        Node::Anchor { .. } => Look::zero(),
        Node::Char { c } => {
            let mut units = Vec::new();
            char_units(*c, &mut units);
            let mut look = Look::with(units.len(), Some(units.len()), ASet::empty());
            for (set, &unit) in look.sets.iter_mut().zip(units.iter()) {
                set.add_range(u32::from(unit), u32::from(unit));
            }
            look
        }
        Node::CharSet(chars) => {
            let mut cps = CodePointSet::new();
            for &c in chars {
                cps.add_one(c);
            }
            Look::class(&cps, unicode)
        }
        Node::Bracket(bc) => {
            if bc.invert {
                Look::class(&bc.cps.inverted(), unicode)
            } else {
                Look::class(&bc.cps, unicode)
            }
        }
        Node::MatchAny => {
            let mut cps = CodePointSet::new();
            cps.add(Interval::new(0, 0x10FFFF));
            Look::class(&cps, unicode)
        }
        Node::MatchAnyExceptLineTerminator => Look::class(&line_terminators(), unicode),
        Node::ByteSequence(..) | Node::ByteSet(..) | Node::BackRef { .. } | Node::StringSet { .. } => Look::unknown(),
        Node::CaptureGroup { contents, .. } => look(contents, unicode, depth + 1),
        Node::Cat(nodes) => {
            let mut found = Look::zero();
            for node in nodes {
                found = Look::cat(&found, &look(node, unicode, depth + 1));
                if found.min == NEVER {
                    break;
                }
            }
            found
        }
        Node::Alt(left, right) => {
            // A chain of alternatives, walked in a loop as in `first`.
            let mut found = look(left, unicode, depth + 1);
            let mut rest: &Node = right;
            loop {
                let (alternative, next) = match rest {
                    Node::Alt(left, right) => (left.as_ref(), Some(right.as_ref())),
                    other => (other, None),
                };
                found = Look::alt(&found, &look(alternative, unicode, depth + 1));
                match next {
                    Some(next) => rest = next,
                    None => return found,
                }
            }
        }
        Node::Loop { loopee, quant, .. } | Node::Loop1CharBody { loopee, quant } => {
            if quant.max == Some(0) {
                return Look::zero();
            }
            let body = look(loopee, unicode, depth + 1);
            if body.min == NEVER {
                return if quant.min == 0 { Look::zero() } else { Look::never() };
            }
            let max = match (quant.max, body.max) {
                (Some(x), Some(y)) => Some(x.saturating_mul(y)),
                _ if body.max == Some(0) => Some(0),
                _ => None,
            };
            let min = quant.min.saturating_mul(body.min);
            if body.min == 0 {
                // Iterations need not advance; give up on the offsets.
                return Look { min, max, sets: Look::unknown().sets };
            }
            // Each iteration consumes at least one unit, so AHEAD of them
            // cover every offset below AHEAD.
            let optional = Look::alt(&body, &Look::zero());
            let mut found = Look::zero();
            for iteration in 1..=quant.max.unwrap_or(AHEAD).min(AHEAD) {
                found = Look::cat(&found, if iteration <= quant.min { &body } else { &optional });
            }
            Look { min, max, sets: found.sets }
        }
    }
}

/// The lookahead test away from the input's start, if any offset says more
/// than "any unit".
fn ahead_for_node(node: &Node, unicode: bool) -> Option<Box<Ahead>> {
    let found = look(node, unicode, 0);
    if found.min == NEVER {
        // No match can begin away from the start: an empty set at offset 0.
        return Some(Box::new(Ahead {
            len: 1,
            scan: (0, AheadSet::Set(UnitSet { low: [0; 8], high: Box::new([]) })),
            checks: Box::new([]),
        }));
    }
    let len = found.min.min(AHEAD);
    let useful = || found.sets[..len].iter().enumerate().filter(|(_, set)| !set.is_full());
    // Scan for the rarest set; ties go to the nearest offset.
    let (offset, scan) = useful().min_by_key(|&(offset, set)| (set.score(), offset))?;
    Some(Box::new(Ahead {
        len,
        scan: (offset, scan.to_ahead_set()),
        checks: useful().filter(|&(other, _)| other != offset).map(|(offset, set)| (offset, set.to_ahead_set())).collect(),
    }))
}

impl Ahead {
    fn scan_score(&self) -> usize {
        match &self.scan.1 {
            AheadSet::Unit(_) => 1,
            AheadSet::Set(set) => set.score(),
        }
    }

    /// Whether a match may begin at `at` (not the input's start).
    #[inline(never)]
    fn accepts(&self, hay: &[u16], at: usize) -> bool {
        if hay.len() < at + self.len {
            return false;
        }
        let (offset, set) = &self.scan;
        set.contains(hay[at + offset]) && self.checks.iter().all(|(offset, set)| set.contains(hay[at + offset]))
    }

    /// The first position at or after `from` (at least 1) where a match may
    /// begin. Out of line, so that the other predicates' scans compile as
    /// they did without it.
    #[inline(never)]
    fn next(&self, hay: &[u16], from: usize) -> Option<usize> {
        let (offset, set) = &self.scan;
        // A match at `at` needs `len` units, so the scanned unit is at most
        // at hay.len() - len + offset.
        let end = (hay.len() + 1).checked_sub(self.len)? + offset;
        let hay_end = &hay[..end];
        let mut i = from + offset;
        loop {
            let found = match set {
                AheadSet::Unit(unit) => find_unit(hay_end, i, *unit)?,
                AheadSet::Set(set) => find_in_set(set, hay_end, i)?,
            };
            let at = found - offset;
            if self.checks.iter().all(|(offset, set)| set.contains(hay[at + offset])) {
                return Some(at);
            }
            i = found + 1;
        }
    }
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
            UnitKind::Ahead(ahead) => ahead.accepts(hay, at),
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
    if let Some(last) = hay.len().checked_sub(4) {
        while i <= last {
            // SAFETY: i + 4 <= hay.len(); an unaligned read of four units,
            // little-endian so that unit i is the lowest lane.
            let word = u64::from_le(unsafe { hay.as_ptr().add(i).cast::<u64>().read_unaligned() });
            let x = word ^ pattern;
            // The lowest lane that is zero sets its high bit; a borrow can
            // only set bits in lanes above a zero one.
            let zero = x.wrapping_sub(LANES) & !x & HIGH;
            if zero != 0 {
                return Some(i + (zero.trailing_zeros() / 16) as usize);
            }
            i += 4;
        }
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
    #[inline(always)]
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
                // `first` has tested the start.
                UnitKind::Ahead(ahead) => ahead.next(hay, i.max(1)),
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
    #[inline(always)]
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
