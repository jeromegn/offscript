//! Bounded source fingerprints used only to choose a valid memory layout.
//! Parsing and code generation always use the new source, including on a false
//! fingerprint match. No old executable code or semantic facts are reused.
use boa_ast::{
    Script,
    function::FunctionBody,
    visitor::{VisitWith, Visitor},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::ops::ControlFlow;

const MAX_NAMES: usize = 65_536;
const MAX_FUNCTIONS: usize = 65_536;
const MAX_REFERENCES: usize = 1_048_576;
const MAX_SOURCE: usize = 16 * 1024 * 1024;
const MAX_NAME_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Evidence {
    pub names: Vec<String>,
    /// Normalized own-body hash and distinct names in first-use order.
    pub functions: Vec<(u64, Vec<u32>)>,
}

struct Bodies(Vec<boa_ast::Span>);
impl<'ast> Visitor<'ast> for Bodies {
    type BreakTy = ();
    fn visit_function_body(&mut self, body: &'ast FunctionBody) -> ControlFlow<()> {
        if self.0.len() >= MAX_FUNCTIONS {
            return ControlFlow::Break(());
        }
        if let Some(span) = body.source_span() {
            self.0.push(span);
        }
        body.visit_with(self)
    }
}

/// Source spans come from the real parser. Only the fingerprint tokenizer is
/// heuristic: uncertain syntax can reduce matching, never change compilation.
pub fn collect(scripts: &[Script], sources: &[&str]) -> Evidence {
    let mut out = Evidence::default();
    let mut dictionary = HashMap::<&str, u32>::new();
    let mut references = 0;
    let mut name_bytes = 0;
    let mut source_bytes = 0;
    for (script, source) in scripts.iter().zip(sources) {
        source_bytes += source.len();
        if source_bytes > MAX_SOURCE {
            break;
        }
        let mut bodies = Bodies(Vec::new());
        let _ = script.visit_with(&mut bodies);
        // Boa's positions count Unicode scalar values, not UTF-8 bytes.
        let mut lines = vec![0];
        let mut chars = source.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            match c {
                '\r' => {
                    let end = if chars.peek().is_some_and(|(_, c)| *c == '\n') {
                        chars.next().unwrap().0 + 1
                    } else {
                        at + 1
                    };
                    lines.push(end);
                }
                '\n' | '\u{2028}' | '\u{2029}' => lines.push(at + c.len_utf8()),
                _ => {}
            }
        }
        // Sparse UTF-8 corrections: minified files are mostly ASCII even
        // when they contain a few Unicode literals. A full character-offset
        // table would temporarily retain eight bytes per source character.
        let mut unicode = Vec::new();
        let mut scalar = 0;
        for (byte, c) in source.char_indices() {
            if c.len_utf8() != 1 {
                unicode.push((scalar, byte, c.len_utf8() - 1));
            }
            scalar += 1;
        }
        let offset = |p: boa_ast::Position| {
            let start = *lines
                .get(p.line_number() as usize - 1)
                .unwrap_or(&source.len());
            let column = p.column_number() as usize - 1;
            let before_line = unicode.partition_point(|&(_, byte, _)| byte < start);
            let extra = if before_line == 0 {
                0
            } else {
                let (scalar, byte, width) = unicode[before_line - 1];
                byte + width - scalar
            };
            let target = start - extra + column;
            let before_target = unicode.partition_point(|&(scalar, _, _)| scalar < target);
            let extra = if before_target == 0 {
                0
            } else {
                let (scalar, byte, width) = unicode[before_target - 1];
                byte + width - scalar
            };
            (target + extra).min(source.len())
        };
        let mut spans: Vec<_> = bodies
            .0
            .into_iter()
            .map(|s| (offset(s.start()), offset(s.end())))
            .collect();
        spans.sort_unstable_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
        spans.dedup();
        // Build immediate-child lists once: deeply nested input must not
        // rescan all descendants for each enclosing body.
        let mut children = vec![Vec::new(); spans.len()];
        let mut stack: Vec<usize> = Vec::new();
        for (index, &(start, end)) in spans.iter().enumerate() {
            while stack.last().is_some_and(|&parent| spans[parent].1 <= start) {
                stack.pop();
            }
            if let Some(&parent) = stack.last() {
                if start > spans[parent].0 && end <= spans[parent].1 {
                    children[parent].push((start, end));
                }
            }
            stack.push(index);
        }
        for ((start, end), children) in spans.into_iter().zip(children) {
            if out.functions.len() >= MAX_FUNCTIONS || references >= MAX_REFERENCES {
                break;
            }
            let mut hash =
                foldhash::fast::FixedState::with_seed(0x7265_6e61_6d65_0001).build_hasher();
            let mut names = HashMap::<(&str, bool), u32>::new();
            let mut ordered = Vec::new();
            let mut at = start;
            for (a, b) in children.into_iter().chain(std::iter::once((end, end))) {
                scan(&source[at..a], &mut hash, &mut names, &mut ordered);
                hash.write_u8(0xfd); // nested body placeholder / end
                at = b;
            }
            if ordered.len() > 4096 || references + ordered.len() > MAX_REFERENCES {
                continue;
            }
            let mut ids = Vec::with_capacity(ordered.len());
            for (name, property) in ordered {
                let id = if let Some(&id) = dictionary.get(name) {
                    id
                } else {
                    if dictionary.len() >= MAX_NAMES || name_bytes + name.len() > MAX_NAME_BYTES {
                        return out;
                    }
                    let id = out.names.len() as u32;
                    name_bytes += name.len();
                    out.names.push(name.to_owned());
                    dictionary.insert(name, id);
                    id
                };
                ids.push(id * 2 + u32::from(property));
            }
            references += ids.len();
            out.functions.push((hash.finish(), ids));
        }
    }
    out
}

fn identifier(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$') || c >= 128
}
fn keyword(s: &str) -> bool {
    matches!(
        s,
        "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "export"
            | "extends"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "import"
            | "in"
            | "instanceof"
            | "new"
            | "return"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "try"
            | "typeof"
            | "var"
            | "void"
            | "while"
            | "with"
            | "yield"
            | "let"
            | "static"
            | "await"
            | "async"
            | "of"
            | "get"
            | "set"
            | "null"
            | "true"
            | "false"
            | "undefined"
    )
}
fn scan<'a>(
    source: &'a str,
    hash: &mut impl Hasher,
    names: &mut HashMap<(&'a str, bool), u32>,
    ordered: &mut Vec<(&'a str, bool)>,
) {
    let bytes = source.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let c = bytes[at];
        at += 1;
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'/' && bytes.get(at) == Some(&b'/') {
            while at < bytes.len() && bytes[at] != b'\n' {
                at += 1;
            }
            continue;
        }
        if c == b'/' && bytes.get(at) == Some(&b'*') {
            at += 1;
            while at + 1 < bytes.len() && &bytes[at..at + 2] != b"*/" {
                at += 1;
            }
            at = (at + 2).min(bytes.len());
            continue;
        }
        // Keep quoted text exact, including escapes. Templates deliberately
        // stay exact too; matching a template is less valuable than guessing.
        if matches!(c, b'\'' | b'"' | b'`') {
            while at < bytes.len() {
                let x = bytes[at];
                at += 1;
                if x == b'\\' {
                    at = (at + 1).min(bytes.len());
                } else if x == c {
                    break;
                }
            }
        } else if c.is_ascii_digit() {
            while at < bytes.len() && (identifier(bytes[at]) || bytes[at] == b'.') {
                at += 1;
            }
        } else if identifier(c) {
            while at < bytes.len() && identifier(bytes[at]) {
                at += 1;
            }
            let word = &source[start..at];
            let property = source[..start].trim_end().ends_with('.')
                || source[at..].trim_start().starts_with(':');
            if property || !keyword(word) {
                let next = names.len() as u32;
                let id = *names.entry((word, property)).or_insert_with(|| {
                    ordered.push((word, property));
                    next
                });
                hash.write_u8(0xfe);
                hash.write_u32(id);
                continue;
            }
        }
        hash.write_u8(0xff);
        hash.write(&bytes[start..at]);
        hash.write_u8(0);
    }
}

/// Unique structural matches vote for a consistent, injective rename. Locals
/// that mean different things in different scopes normally lose the vote.
/// Ambiguous body groups do not vote. Conflicting naming domains compete for
/// one address; deterministic vote order chooses an injective permutation.
pub fn infer(old: &Evidence, new: &Evidence) -> Vec<(usize, usize)> {
    fn unique(e: &Evidence) -> HashMap<u64, Option<&[u32]>> {
        let mut map = HashMap::new();
        for (hash, names) in &e.functions {
            map.entry(*hash)
                .and_modify(|v| *v = None)
                .or_insert(Some(names.as_slice()));
        }
        map
    }
    let a = unique(old);
    let b = unique(new);
    let mut votes = HashMap::<(u32, u32), u32>::new();
    for (hash, names) in &new.functions {
        let (Some(Some(before)), Some(Some(after))) = (a.get(hash), b.get(hash)) else {
            continue;
        };
        if before.len() != after.len() {
            continue;
        }
        // Each unique function contributes one vote per distinct name.
        for (&x, &y) in before.iter().zip(names) {
            if x as usize / 2 >= old.names.len() || y as usize / 2 >= new.names.len() {
                continue;
            }
            *votes.entry((x, y)).or_default() += 1;
        }
    }
    // Names share one runtime address namespace even when a minifier uses
    // separate naming domains for properties and bindings. Choose an
    // injective permutation by the strongest combined evidence; names lost
    // to a conflicting predecessor fall back to ordinary placement.
    let mut property_total = 0u64;
    let mut property_changes = 0u64;
    for (&(x, y), &count) in &votes {
        if x % 2 == 1 && y % 2 == 1 {
            property_total += u64::from(count);
            if old.names[x as usize / 2] != new.names[y as usize / 2] {
                property_changes += u64::from(count);
            }
        }
    }
    // Mostly unchanged properties indicate local-variable minification rather
    // than a bundle-wide name permutation. Those spellings are scope-local:
    // following their votes can move names used by otherwise unchanged code.
    // Keep the exact-name path unless property renaming supplies evidence of
    // a global permutation. Pure identifier-only inputs have no property votes.
    if property_changes * 20 < property_total {
        return Vec::new();
    }
    let mut combined = HashMap::<(usize, usize), u32>::new();
    for ((x, y), count) in votes {
        if x % 2 == y % 2 {
            *combined
                .entry((x as usize / 2, y as usize / 2))
                .or_default() += count;
        }
    }
    let mut candidates: Vec<_> = combined.into_iter().collect();
    candidates.sort_unstable_by_key(|&((x, y), count)| (std::cmp::Reverse(count), x, y));
    let mut used_old = vec![false; old.names.len()];
    let mut used_new = vec![false; new.names.len()];
    let mut out = Vec::new();
    for ((a, b), _) in candidates {
        if used_old[a] || used_new[b] {
            continue;
        }
        used_old[a] = true;
        used_new[b] = true;
        out.push((a, b));
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evidence(source: &str) -> Evidence {
        let script = boa_parser::Parser::new(boa_parser::Source::from_bytes(source))
            .parse_script(
                &boa_ast::scope::Scope::default(),
                &mut boa_interner::Interner::default(),
            )
            .unwrap();
        collect(&[script], &[source])
    }
    #[test]
    fn consistent_cycles_and_ambiguous_groups() {
        let a = evidence(
            "function f(a){return g.aa(a)+1}function h(a){return g.aa(a)+2}function j(a){return g.aa(a)+3}function k(a){return g.bb(a)+4}function m(a){return g.bb(a)+5}function n(a){return g.bb(a)+6}",
        );
        let b = evidence(
            "function f(z){return g.bb(z)+1}function h(z){return g.bb(z)+2}function j(z){return g.bb(z)+3}function k(z){return g.aa(z)+4}function m(z){return g.aa(z)+5}function n(z){return g.aa(z)+6}",
        );
        let pairs: Vec<_> = infer(&a, &b)
            .into_iter()
            .map(|(x, y)| (a.names[x].as_str(), b.names[y].as_str()))
            .collect();
        assert!(
            pairs.contains(&("aa", "bb")) && pairs.contains(&("bb", "aa")),
            "{pairs:?}"
        );
        let ambiguous = evidence(
            "function f(){return g.aa()}function h(){return g.aa()}function j(){return g.aa()}",
        );
        assert!(infer(&ambiguous, &ambiguous).is_empty());
    }
    #[test]
    fn local_votes_cannot_move_stable_public_properties() {
        let old = evidence(
            "function f(){return b()+g.a()}function h(){return b()+g.keep()}function j(){return b()+g.other()}",
        );
        let new = evidence(
            "function f(){return a()+g.a()}function h(){return a()+g.keep()}function j(){return a()+g.other()}",
        );
        let pairs: Vec<_> = infer(&old, &new)
            .into_iter()
            .map(|(x, y)| (old.names[x].as_str(), new.names[y].as_str()))
            .collect();
        assert!(
            pairs.is_empty(),
            "scope-local renames keep exact placement: {pairs:?}"
        );
    }

    #[test]
    fn nested_edits_do_not_change_parent_fingerprint() {
        let a = evidence("function f(){return function(){return g.aa()+1}}");
        let b = evidence("function f(){return function(){return g.bb()+99}}");
        assert_eq!(a.functions[0].0, b.functions[0].0);
        assert_ne!(a.functions[1].0, b.functions[1].0);
        let _ =
            evidence("// é\nfunction f(){return 'é' + g.aa}\r\nfunction h(){return `é${g.bb}`}");
    }
}
