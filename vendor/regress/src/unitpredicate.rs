//! Ferroscript: start predicates over UTF-16 code units.
//!
//! The UTF-16 executor cannot use the byte-oriented start predicates, so it
//! tried a match at every position. This computes, from the IR, what the
//! first code unit of any match must be: a literal prefix or a set of code
//! units. A position whose unit cannot start a match is skipped without
//! entering the backtracker. The predicate is only a necessary condition;
//! the backtracker still decides every candidate.
use crate::codepointset::{CodePointSet, Interval};
use crate::ir::Node;
#[cfg(not(feature = "std"))]
use alloc::{boxed::Box, vec::Vec};

/// Units of a literal prefix kept for the search; longer prefixes are
/// truncated, which keeps the predicate a necessary condition.
const MAX_LITERAL_UNITS: usize = 16;

/// The first code unit of a match, or its first units.
#[derive(Debug, Clone)]
pub enum UnitPredicate {
    /// No constraint.
    Arbitrary,
    /// Every match begins with these units (at least one).
    Literal(Box<[u16]>),
    /// Every match begins with a unit in this set.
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

struct First {
    start: Start,
    /// Whether the node can match the empty string.
    nullable: bool,
    /// Whether every match of the node is empty (an assertion).
    zero_width: bool,
}

impl First {
    fn new(start: Start, nullable: bool) -> First {
        First { start, nullable, zero_width: false }
    }

    fn zero_width() -> First {
        First { start: Start::Nothing, nullable: true, zero_width: true }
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
        Node::Empty | Node::Goal => First::zero_width(),
        Node::Anchor { .. } | Node::WordBoundary { .. } | Node::LookaroundAssertion { .. } => {
            First::zero_width()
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
            // and assertions), extend it; otherwise take the union of the
            // children's starts up to the first that cannot be empty.
            let mut prefix: Vec<u16> = Vec::new();
            let mut exact = true;
            let mut start = Start::Nothing;
            for node in nodes {
                let next = first(node);
                if exact {
                    if next.zero_width {
                        continue;
                    }
                    if let (Start::Seq(units, child_exact), false) = (&next.start, next.nullable) {
                        prefix.extend_from_slice(units);
                        if *child_exact {
                            continue;
                        }
                        return First::new(Start::Seq(prefix, false), false);
                    }
                    if !prefix.is_empty() {
                        return First::new(Start::Seq(prefix, false), false);
                    }
                    exact = false;
                }
                start = union(start, next.start);
                if !next.nullable {
                    return First::new(start, false);
                }
            }
            if exact {
                if prefix.is_empty() {
                    return First::zero_width();
                }
                return First::new(Start::Seq(prefix, true), false);
            }
            First::new(start, true)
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
                    nullable: found.nullable || alternative.nullable,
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
                return First::zero_width();
            }
            let body = first(loopee);
            let start = match body.start {
                Start::Seq(units, _) => Start::Seq(units, false),
                other => other,
            };
            First { start, nullable: quant.min == 0 || body.nullable, zero_width: body.zero_width }
        }
    }
}

/// The predicate of a pattern, given its top-level node.
pub fn predicate_for_node(node: &Node) -> UnitPredicate {
    let found = first(node);
    if found.nullable {
        return UnitPredicate::Arbitrary;
    }
    match found.start {
        Start::Nothing | Start::Any => UnitPredicate::Arbitrary,
        Start::Seq(mut units, _) => {
            units.truncate(MAX_LITERAL_UNITS);
            UnitPredicate::Literal(units.into_boxed_slice())
        }
        Start::Set(set) => {
            if set.intervals() == [Interval::new(0, 0xFFFF)] {
                UnitPredicate::Arbitrary
            } else {
                UnitPredicate::Set(Box::new(UnitSet::new(&set)))
            }
        }
    }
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
        let mut i = from;
        loop {
            let found = match self {
                UnitPredicate::Arbitrary => return if i <= hay.len() { Some(i) } else { None },
                UnitPredicate::Literal(units) => {
                    let mut at = i;
                    loop {
                        let found = find_unit(hay, at, units[0])?;
                        if hay[found..].starts_with(units) {
                            break found;
                        }
                        at = found + 1;
                    }
                }
                UnitPredicate::Set(set) => {
                    let mut at = i;
                    loop {
                        if at >= hay.len() {
                            return None;
                        }
                        if set.contains(hay[at]) {
                            break at;
                        }
                        at += 1;
                    }
                }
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
        match self {
            UnitPredicate::Arbitrary => true,
            UnitPredicate::Literal(units) => hay.get(at..).is_some_and(|rest| rest.starts_with(units)),
            UnitPredicate::Set(set) => hay.get(at).is_some_and(|&unit| set.contains(unit)),
        }
    }
}
