//! Whether a program can create or run a regular expression, or call
//! `String.prototype.normalize` or `localeCompare`.
//!
//! The embedded regex engine and the Unicode normalizer are large, so
//! programs that provably cannot reach one are compiled without it. The two analyses differ only in
//! the entry points they look for ([`Feature`]): every path to a built-in
//! that the program does not name goes through the same reflection, computed
//! keys and dynamic code. This is a sound,
//! deliberately conservative syntactic analysis of the program's own scripts
//! (the user's source and, for Test262, the harness), run once over the AST.
//! The runtime preludes are trusted: they never name an engine's entry
//! points (checked by a test below).
//!
//! A RegExp exists only through a literal, the `RegExp` constructor, or
//! `String.prototype.match`, `matchAll` and `search`; every other path into
//! the engine needs an existing RegExp. Those values are reachable only by
//! naming them, by a dynamically computed property key, or through
//! reflection that hands out properties by enumerated or dynamic name. So
//! the program "may use RegExp" when any of these appears:
//!
//! - a regular expression literal;
//! - a trigger name ([`Feature::entries`], [`COMMON_TRIGGERS`]) as an identifier, property name, object
//!   or pattern key, string literal or template string;
//! - a property read or write whose key is not provably harmless: a
//!   constant other than a trigger name, a primitive that is not a string
//!   (tracked through loop counters and other local bindings), or a
//!   concatenation that must start or end with such a value;
//! - reflection that reads properties by key, other than in harmless shapes:
//!   `Reflect` other than as `Reflect.m`, `Reflect.get` and
//!   `getOwnPropertyDescriptor` other than as direct calls with a harmless
//!   key, `JSON.stringify` with a property list that is not a literal array
//!   of constants;
//! - dynamic code: `with`, `import()`, `eval`, `Function`, or a call of a
//!   property named `constructor`.
mod oxc;
mod web_aliases;
pub(crate) use oxc::features as oxc_features;
pub(crate) use oxc::whole_features;

use std::fmt;

/// What a program might reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feature {
    /// The regex engine: a RegExp is created by a literal, the `RegExp`
    /// constructor, or `match`, `matchAll` and `search` with a pattern that is
    /// not already a RegExp.
    RegExp,
    /// The Unicode normalizer: `normalize`, `localeCompare`, and URL's IDNA
    /// processing call it. A program that names `localeCompare` also gets Intl,
    /// whose collator replaces the runtime's version, but a
    /// computed key can still reach that version where Intl is not linked.
    Normalizer,
    /// Temporal: the global `Temporal` and `Date.prototype.toTemporalInstant`.
    /// Unlike the engines above, its values live on the global object (and
    /// `Date.prototype`) only, under names no other built-in has, so a
    /// computed key or key-reading reflection reaches it only with a key the
    /// program assembled at run time; those are not triggers for it.
    Temporal,
    /// Intl: the global `Intl` and the locale-sensitive
    /// methods it replaces. Like Temporal's, its analysis does not treat
    /// computed keys or key-reading reflection as triggers: without Intl
    /// those methods keep their locale-independent versions, so a program
    /// that reaches them only through a key it assembles at run time still
    /// works, and programs that never name Intl stay byte-identical.
    Intl,
    Web(crate::web_platform::Group),
}

impl Feature {
    /// The entry points: names whose every appearance makes the program
    /// "may use" the feature.
    fn entries(self) -> &'static [&'static str] {
        match self {
            Self::RegExp => &["URLPattern", "RegExp", "match", "matchAll", "search"],
            Self::Normalizer => &["normalize", "localeCompare", "URL", "URLPattern"],
            Self::Temporal => &["Temporal", "toTemporalInstant"],
            Self::Intl => &["Intl", "toLocaleString", "toLocaleDateString", "toLocaleTimeString", "localeCompare"],
            Self::Web(group) => crate::web_platform::GROUPS[group as usize].names,
        }
    }

    fn triggers(self) -> impl Iterator<Item = &'static str> {
        self.entries().iter().chain(COMMON_TRIGGERS).copied()
    }
}

/// Names whose every appearance makes the program "may use" any feature:
/// reflection that hands out properties by enumerated or dynamic name,
/// dynamic code, and the runtime's internal objects, which user code can
/// reach by name. Names starting with `__fs` (the preludes' globals) are
/// triggers too.
pub(crate) const COMMON_TRIGGERS: &[&str] = &[
    "Proxy",
    "getOwnPropertyNames",
    "getOwnPropertyDescriptors",
    "ownKeys",
    "__lookupGetter__",
    "__lookupSetter__",
    "eval",
    "Function",
    "JAWSM",
    "__es",
];
/// Prefix of the preludes' global helpers.
const INTERNAL_PREFIX: &str = "__fs";
/// Internal globals audited as harmless: the Test262 executor's
/// [[IsHTMLDDA]] object (src/conformance.rs), which its bootstrap reads, is a
/// function that returns null or undefined; `__fs_test262_create_realm`
/// (src/realms.rs) only creates a realm and returns its global object, whose
/// RegExp a program reaches only through names this analysis sees.
/// `__fs_test262_eval_script` (src/realms.rs) exists only in a runtime that
/// compiles code at run time, which links the engine anyway.
/// `__fs_test262_agent` (src/test262_agents.rs) returns only strings,
/// numbers, BigInts and SharedArrayBuffers; agents run in their own stores.
const HARMLESS_INTERNALS: &[&str] = &[
    "__fs_test262_html_dda",
    "__fs_test262_create_realm",
    "__fs_test262_eval_script",
    "__fs_test262_agent",
];
/// Names that are harmless in some shapes only; see [`Class`].
const CONDITIONAL: &[&str] = &["Reflect", "getOwnPropertyDescriptor", "stringify", "constructor"];

/// Why a program may use the feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// A regular expression literal.
    Literal,
    /// A trigger name (`__fs` for the preludes' globals).
    Name(&'static str),
    /// A property read with a key that is not provably harmless.
    ComputedRead,
    /// A property write with a key that is not provably harmless.
    ComputedWrite,
    /// Reflection outside the permitted shapes.
    Reflection(&'static str),
    /// Dynamic code.
    DynamicCode(&'static str),
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Literal => f.write_str("regular expression literal"),
            Self::Name(name) => write!(f, "name {name}"),
            Self::ComputedRead => f.write_str("computed property read"),
            Self::ComputedWrite => f.write_str("computed property write"),
            Self::Reflection(what) => write!(f, "reflection: {what}"),
            Self::DynamicCode(what) => write!(f, "dynamic code: {what}"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Analysis {
    pub reasons: Vec<Reason>,
    pub keys: Vec<String>,
}

impl Feature {
    pub fn index(self) -> usize {
        match self { Self::RegExp => 0, Self::Normalizer => 1, Self::Temporal => 2, Self::Intl => 3, Self::Web(group) => 4 + group as usize }
    }
}

/// Independent parsing used by analysis consistency tests only.
#[cfg(test)]
pub(crate) fn source_features(source: &str) -> anyhow::Result<[bool; 4]> {
    with_source(source, |program, scoping| oxc_features(program, scoping, [false; 4]))
}

/// Diagnostic-only parsing: flags never select a different lowerer or policy.
#[cold]
pub(crate) fn analyze_sources(sources: &[&str]) -> anyhow::Result<Box<[Analysis; 4]>> {
    let mut result = Box::new(std::array::from_fn(|_| Analysis::default()));
    for source in sources {
        let analyses = with_source(source, oxc::analyze)?;
        for (result, report) in result.iter_mut().zip(*analyses) {
            for reason in report.reasons {
                if !result.reasons.contains(&reason) { result.reasons.push(reason); }
            }
            for key in report.keys {
                if result.keys.len() < 16 && !result.keys.contains(&key) { result.keys.push(key); }
            }
        }
    }
    Ok(result)
}

fn with_source<T>(source: &str, work: impl FnOnce(&oxc_ast::ast::Program<'_>, &oxc_semantic::Scoping) -> T) -> anyhow::Result<T> {
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
        .with_options(crate::early_errors::options(Default::default())).parse();
    anyhow::ensure!(parsed.diagnostics.is_empty(), "oxc feature syntax: {:?}", parsed.diagnostics);
    let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
    anyhow::ensure!(checked.diagnostics.is_empty(), "oxc feature semantics: {:?}", checked.diagnostics);
    Ok(work(&parsed.program, checked.semantic.scoping()))
}

/// How a name is treated.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Plain,
    Trigger(&'static str),
    /// Only `Reflect.m`; `get` and `getOwnPropertyDescriptor` only as
    /// direct calls with a harmless key.
    Reflect,
    /// Only a direct call with a harmless key argument.
    GetOwnPropertyDescriptor,
    /// Only a direct call whose property list is absent or constant.
    Stringify,
    /// Reading is harmless (`x.constructor === C`); calling it reaches the
    /// Function constructor.
    Constructor,
}

fn classify(name: &str, feature: Feature) -> Class {
    if name.starts_with(INTERNAL_PREFIX) && !HARMLESS_INTERNALS.contains(&name) {
        return Class::Trigger(INTERNAL_PREFIX);
    }
    if let Some(trigger) = feature.triggers().find(|trigger| *trigger == name) {
        return Class::Trigger(trigger);
    }
    match name {
        "Reflect" => Class::Reflect,
        "getOwnPropertyDescriptor" => Class::GetOwnPropertyDescriptor,
        "stringify" => Class::Stringify,
        "constructor" => Class::Constructor,
        _ => Class::Plain,
    }
}

/// Whether a computed key of this exact value could select a value that
/// leads to the feature (or a conditional reflective function).
fn dangerous_key(name: &str, feature: Feature) -> bool {
    classify(name, feature) != Class::Plain
}

/// Whether every string starting with `prefix` is a harmless key.
fn safe_prefix(prefix: &str, feature: Feature) -> bool {
    !prefix.is_empty()
        && !prefix.starts_with(INTERNAL_PREFIX)
        && !INTERNAL_PREFIX.starts_with(prefix)
        && !feature.triggers().chain(CONDITIONAL.iter().copied()).any(|name| name.starts_with(prefix))
}

/// How a property name is used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Read as a value (`x.name`, or the key of a destructuring pattern).
    Value,
    /// The callee of a call whose arguments the caller checks.
    Callee,
    /// Defines a property of a new object or class (`{ name: v }`).
    Definition,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn analyze_sources(sources: &[&str], feature: Feature) -> anyhow::Result<Analysis> {
        Ok(std::mem::take(&mut super::analyze_sources(sources)?[feature.index()]))
    }

    fn reasons(source: &str) -> Vec<Reason> {
        feature_reasons(source, Feature::RegExp)
    }

    fn feature_reasons(source: &str, feature: Feature) -> Vec<Reason> {
        let report = analyze_sources(&[source], feature).unwrap();
        let flags = source_features(source).unwrap();
        assert_eq!(flags[feature.index()], !report.reasons.is_empty(), "{source}");
        report.reasons
    }

    fn may_use_regexp(sources: &[&str]) -> bool {
        !analyze_sources(sources, Feature::RegExp).unwrap().reasons.is_empty()
    }
    fn may_use_normalizer(sources: &[&str]) -> bool {
        !analyze_sources(sources, Feature::Normalizer).unwrap().reasons.is_empty()
    }

    #[track_caller]
    fn omitted(source: &str) {
        let found = reasons(source);
        assert!(found.is_empty(), "expected no RegExp use in {source:?}, found {found:?}");
    }

    #[track_caller]
    fn included(source: &str, reason: Reason) {
        let found = reasons(source);
        assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
    }

    #[test]
    fn diagnostic_examples_are_bounded() {
        let padding = "é".repeat(500);
        let keys = (0..40).map(|i| format!("o[key + '{i}{padding}']")).collect::<Vec<_>>().join(",");
        let source = format!("function f(o, key) {{ return [{keys}]; }}");
        let reports = super::analyze_sources(&[&source]).unwrap();
        let flags = source_features(&source).unwrap();
        for (index, report) in reports.iter().enumerate() {
            assert_eq!(flags[index], !report.reasons.is_empty());
            assert!(report.keys.len() <= 16);
            assert!(report.keys.iter().all(|key| key.chars().count() <= 160));
        }
        assert_eq!(reports[Feature::RegExp.index()].keys.len(), 16);
    }

    #[test]
    fn ordinary_programs_cannot_reach_regexp() {
        omitted("print(1 + 2);");
        omitted("function f(a, b) { return a.x + b.y; } print(f({x: 1}, {y: 2}));");
        omitted("var o = { a: 1, b: [1, 2], c: function () { return this.a; } }; o.c();");
        omitted("class A extends Object { constructor() { super(); this.x = 1; } get y() { return 2; } }");
        omitted("'a,b'.split(','); 'abc'.replace('a', 'b'); 'abc'.replaceAll('b', 'c');");
        omitted("'abc'.indexOf('b'); 'abc'.includes('b'); 'abc'.startsWith('a');");
        omitted("try { throw new Error('x'); } catch (e) { print(e.message); }");
        omitted("x.constructor === Object; print(this.constructor.name);");
        omitted("label: for (;;) { break label; }");
        omitted("'use strict'; async function f() { await 1; } function* g() { yield 1; }");
        omitted("Object.assign(globalThis, JSON.parse('{\"Symbol\": {\"iterator\": \"mat\"}}'));");
    }

    #[test]
    fn regexp_entry_points_are_triggers() {
        // RegExp objects come from literals, the constructor, and String's
        // match, matchAll and search with a non-RegExp argument.
        included("/x/;", Reason::Literal);
        included("var f = () => /a+/g.test('aa');", Reason::Literal);
        included("new RegExp('x');", Reason::Name("RegExp"));
        included("RegExp('x');", Reason::Name("RegExp"));
        included("globalThis.RegExp;", Reason::Name("RegExp"));
        included("globalThis['RegExp'];", Reason::Name("RegExp"));
        included("globalThis[`RegExp`];", Reason::Name("RegExp"));
        included("'abc'.match('b');", Reason::Name("match"));
        included("s.matchAll(t);", Reason::Name("matchAll"));
        included("s.search(t);", Reason::Name("search"));
        included("s?.search(t);", Reason::Name("search"));
        included("String.prototype['match'].call(s);", Reason::Name("match"));
        included("var { match } = String.prototype;", Reason::Name("match"));
        included("var { search: find } = '';", Reason::Name("search"));
        included("({ match: 1 });", Reason::Name("match"));
        included("class A { matchAll() {} }", Reason::Name("matchAll"));
        included("var name = 'match';", Reason::Name("match"));
        included("var name = `search`;", Reason::Name("search"));
        included("String.raw`match`;", Reason::Name("match"));
        included("Symbol.match;", Reason::Name("match"));
        included("var match = 1;", Reason::Name("match"));
    }

    #[test]
    fn harmless_keys_are_allowed() {
        omitted("a[0]; a[1.5]; a[-1]; a[true]; a[null]; a[void 0]; a[1n];");
        omitted("a['x']; a[`y`]; a['on' + name]; a[`key:${name}`]; a[typeof x];");
        omitted("function f(a, i, j, w) { return a[i + j * w] + a[i * 2] + a[i | 0] + a[i >>> 0] + a[-i] + a[i % 3]; }");
        omitted("function f(a, n) { return a[n - 1] + a[a.length - 1] + a[n + 1] + a[1 + n] + a['' + 1]; }");
        omitted("function f(a, k) { return a[k++] + a[--k] + a[k < 1] + a[!k] + a[k in a]; }");
        omitted("function f(a, k) { return a[k ? 1 : 2] + a[(k, 3)] + a[k && 4]; }");
        omitted("function f(a) { for (var i = 0; i < a.length; i++) a[i] = a[i] + 1; }");
        omitted("function f(a) { for (let i = 0; i < a.length; i++) { a[i] += 1; a[i]++; } }");
        omitted("function f(a) { var i = 0, n = a.length; while (i < n) { a[i]; i += 2; } }");
        omitted("function f(a) { var i; for (i = a.length - 1; i >= 0; i--) a[i]; }");
        omitted("function f(a) { var i = 0; var j = i + 1; return a[j]; }");
        omitted("function f(a) { var i = 0, j = 1; return a[i += j]; }");
        omitted("function f(a) { var i = 0; return a[`${i}x`]; }");
        omitted("function f(a) { var i = 0; function g() { i = i * 2; } g(); return a[i]; }");
        omitted("let i = 0; for (; i < 3; i++) a[i]; function f() { return a[i]; }");
        omitted("function f() { return a[k]; } const k = 2;");
        omitted("function f() { return arguments[0] + arguments[1]; }");
        omitted("function f(o) { return Object.getOwnPropertyDescriptor(o, 'x'); }");
        omitted("function f(o, i) { return Object.getOwnPropertyDescriptor(o, i * 1); }");
        omitted("Reflect.get(o, 'x'); Reflect.get(o, 0); Reflect.apply(f, null, []);");
        omitted("Reflect.construct(F, []); Reflect.defineProperty(o, 'x', {}); Reflect.has(o, k);");
        // The Test262 bootstrap passes Reflect.apply on.
        omitted("(function (apply) { apply(f, null, []); })(Reflect.apply);");
        omitted("JSON.stringify(x); JSON.stringify(x, null, 2); JSON.stringify(x, ['a', 1]);");
        omitted("JSON.stringify(x, function (k, v) { return v; }); JSON.stringify(x, (k, v) => v);");
        // Definitions with computed keys only create properties.
        omitted("var o = { [k]: 1, [k + 'x']() {} }; class A { [k]() {} static [k] = 1; }");
        omitted("class A { [Symbol.iterator]() {} }");
    }

    #[test]
    fn unprovable_keys_are_triggers() {
        included("function f(o, k) { return o[k]; }", Reason::ComputedRead);
        included("function f(o, k) { o[k] = 1; }", Reason::ComputedWrite);
        included("function f(o, k) { delete o[k]; }", Reason::ComputedWrite);
        included("function f(o, k) { o[k]++; }", Reason::ComputedRead);
        included("function f(o, k) { o[k] += 1; }", Reason::ComputedRead);
        included("function f(o, k) { o[k](); }", Reason::ComputedRead);
        included("''['mat' + 'ch'];", Reason::ComputedRead);
        included("function f(a) { return ''['m' + a]; }", Reason::ComputedRead);
        included("function f(a) { return ''[a + 'h']; }", Reason::ComputedRead);
        included("function f(a) { return ''['_' + a]; }", Reason::ComputedRead);
        included("function f(a) { return ''[`${a}`]; }", Reason::ComputedRead);
        included("function f(o) { return o[o.k]; }", Reason::ComputedRead);
        included("function f(o) { return o[g()]; }", Reason::ComputedRead);
        included("function f(o) { return o[String.raw`ma${''}tch`]; }", Reason::ComputedRead);
        included("function f(o) { return o[{ toString() { return 'x'; } }]; }", Reason::ComputedRead);
        included("class A extends B { f(k) { return super[k]; } }", Reason::ComputedRead);
        included("function f(o, k) { return o?.[k]; }", Reason::ComputedRead);
        included("function f(o, k) { var { [k]: v } = o; }", Reason::ComputedRead);
        included("function f(o, k) { var v; ({ [k]: v } = o); }", Reason::ComputedRead);
        included("function f(o, k, v) { [o[k]] = v; }", Reason::ComputedWrite);
        included("function f(o, k) { for (o[k] of []); }", Reason::ComputedWrite);
        included("for (var k in o) o[k];", Reason::ComputedRead);
        included("function f(k) { return ''[arguments[0]]; }", Reason::ComputedRead);
        included("var g = { get x() { return ''['ma' + 'tch']; } };", Reason::ComputedRead);
    }

    #[test]
    fn primitive_bindings_are_resolved_lexically() {
        // A script-level var is a global object property.
        included("var i = 0; a[i];", Reason::ComputedRead);
        // An undeclared name is a global object property.
        included("function f() { return a[i]; }", Reason::ComputedRead);
        included("{ let i = 0; } a[i];", Reason::ComputedRead);
        // Other bindings of the same name do not matter.
        omitted("function f(a) { for (var i = 0; i < 3; i++) a[i]; } function g(i) { var j = i; }");
        omitted("function f(a) { let i = 0; { let i = 'x'; } try {} catch (i) {} return a[i]; }");
        omitted("function f(a) { var i = 0; function g(i) { i = 'x'; } return a[i]; }");
        // Any declaration or write of the binding that may store a string
        // or object, including from a closure.
        included("function f() { var i = 0; function h() { i = 'mat' + 'ch'; } h(); return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = 0; [i] = ['x']; return ''[i]; }", Reason::ComputedRead);
        included("function f(o) { var i = 0; ({ i } = o); return ''[i]; }", Reason::ComputedRead);
        included("function f(o) { var i = 0; for (i in o); return ''[i]; }", Reason::ComputedRead);
        included("function f(o) { var i = 0; for (var i of o); return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = j; return ''[i]; }", Reason::ComputedRead);
        included("function f(s) { var i = s.length; return ''[i]; }", Reason::ComputedRead);
        included("function f(s) { var i = 0; i += s; return ''[i]; }", Reason::ComputedRead);
        included("function f() { let i = 0; { i = 'x'; } return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = 0; try {} catch (e) { i = e; } return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = 0; function i() {} return ''[i]; }", Reason::ComputedRead);
        // Annex B: a block function also assigns the function-scoped name.
        included("function f() { var i = 0; { function i() {} } return ''[i]; }", Reason::ComputedRead);
        included("function f() { let i = 0; class C { m() { i = {}; } } return ''[i]; }", Reason::ComputedRead);
        included("function f() { var j = 0; var i = j; j = {}; return ''[i]; }", Reason::ComputedRead);
        included("function f() { var arguments = 0; return ''[arguments]; }", Reason::ComputedRead);
        included("function f(o) { try { throw 1; } catch (i) { o[i]; var i = 0; } }", Reason::ComputedRead);
    }

    #[test]
    fn reflection_is_a_trigger() {
        included("Reflect.get(o, k);", Reason::ComputedRead);
        included("Reflect.getOwnPropertyDescriptor(o, k);", Reason::ComputedRead);
        included("Reflect.get(...args);", Reason::ComputedRead);
        included("Reflect.ownKeys(o);", Reason::Name("ownKeys"));
        included("var R = Reflect;", Reason::Reflection("Reflect"));
        included("typeof Reflect;", Reason::Reflection("Reflect"));
        included("globalThis.Reflect.get(o, 'x');", Reason::Reflection("Reflect"));
        included("var get = Reflect.get;", Reason::Reflection("Reflect.get"));
        included("Reflect.getOwnPropertyDescriptor.call(null, o, k);", Reason::Reflection("Reflect.get"));
        included("var keys = Reflect.ownKeys;", Reason::Name("ownKeys"));
        included("Reflect['get'](o, k);", Reason::ComputedRead);
        included("Object.getOwnPropertyDescriptor(o, k);", Reason::ComputedRead);
        included("var g = Object.getOwnPropertyDescriptor;", Reason::Reflection("getOwnPropertyDescriptor"));
        included("var { getOwnPropertyDescriptor } = Object;", Reason::Reflection("getOwnPropertyDescriptor"));
        included("Object.getOwnPropertyDescriptors(o);", Reason::Name("getOwnPropertyDescriptors"));
        included("Object.getOwnPropertyNames(o);", Reason::Name("getOwnPropertyNames"));
        included("o.__lookupGetter__('x');", Reason::Name("__lookupGetter__"));
        included("new Proxy({}, {});", Reason::Name("Proxy"));
        included("JSON.stringify(x, keys);", Reason::Reflection("JSON.stringify property list"));
        included("JSON.stringify(x, [k]);", Reason::Reflection("JSON.stringify property list"));
        included("JSON.stringify(x, undefined, 2);", Reason::Reflection("JSON.stringify property list"));
        included("JSON.stringify(...args);", Reason::Reflection("JSON.stringify property list"));
        included("var s = JSON.stringify;", Reason::Reflection("JSON.stringify"));
        included("JSON.stringify.call(null, x, keys);", Reason::Reflection("JSON.stringify"));
        included("JSON?.stringify(x);", Reason::Reflection("JSON.stringify"));
    }

    #[test]
    fn dynamic_code_and_internals_are_triggers() {
        included("eval('1');", Reason::Name("eval"));
        included("Function('return 1')();", Reason::Name("Function"));
        included("with (o) { x; }", Reason::DynamicCode("with"));
        included("import('x');", Reason::DynamicCode("import()"));
        let constructor = Reason::DynamicCode("call of a constructor property");
        included("f.constructor('return 1');", constructor);
        included("new f.constructor('return 1');", constructor);
        included("f['constructor']('return 1');", constructor);
        included("f.constructor.call(null, 'x');", constructor);
        included("f?.constructor('x');", constructor);
        included("class A extends B { f() { super.constructor('x'); } }", constructor);
        included("__fsEach([], f);", Reason::Name("__fs"));
        included("globalThis.__fsCollectionPut;", Reason::Name("__fs"));
        included("var k = '__fsQueue';", Reason::Name("__fs"));
        included("JAWSM.ToString(1);", Reason::Name("JAWSM"));
        included("__es.call0(f);", Reason::Name("__es"));
    }

    /// Every Test262 case starts with the runner's bootstrap.
    #[test]
    fn the_test262_bootstrap_cannot_reach_regexp() {
        omitted(include_str!("../scripts/test262-bootstrap.js"));
    }

    #[test]
    fn every_script_of_the_program_counts() {
        let scripts = ["var harness = 1;", "harness.search;"];
        assert!(may_use_regexp(&scripts));
        // Each script is checked independently: an earlier script's lexical
        // binding does not prove a later computed key is numeric.
        let scripts = ["let i = 0;", "a[i];"];
        assert!(may_use_regexp(&scripts));
    }

    /// The concatenation rule relies on no trigger name (or prelude global)
    /// starting or ending with the string of a non-string primitive.
    #[test]
    fn primitive_strings_are_never_an_affix_of_a_trigger() {
        let affixes = ["undefined", "null", "true", "false", "NaN", "Infinity"];
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '.');
        let mut names: Vec<String> = [Feature::RegExp, Feature::Normalizer]
            .into_iter()
            .flat_map(Feature::triggers)
            .chain(CONDITIONAL.iter().copied())
            .map(|s| s.to_string())
            .collect();
        for source in crate::backend::RUNTIME_SOURCES.iter().chain(crate::web_platform::trusted_sources()) {
            names.extend(with_source(source, |_, scoping| {
                scoping.iter_bindings_in(scoping.root_scope_id())
                    .map(|symbol| scoping.symbol_name(symbol).to_owned()).collect::<Vec<_>>()
            }).unwrap());
        }
        for name in names.iter().filter(|name| {
            [Feature::RegExp, Feature::Normalizer].into_iter().any(|feature| dangerous_key(name, feature))
        }) {
            assert!(!digit(name.chars().next()) && !digit(name.chars().last()), "{name}");
            for affix in affixes {
                assert!(!name.starts_with(affix) && !name.ends_with(affix), "{name}");
            }
        }
    }

    /// The decision covers the program but not the preludes, and the
    /// option overrides it.
    #[test]
    fn compilation_links_the_engine_as_decided() {
        use crate::{JavascriptOptions, RegExpEngine};
        for (source, engine, linked) in [
            ("print(1);", RegExpEngine::Auto, false),
            ("print('abc'.search('b'));", RegExpEngine::Auto, true),
            ("print(1);", RegExpEngine::Always, true),
            ("print('abc'.search('b'));", RegExpEngine::Never, false),
        ] {
            let options = JavascriptOptions { regexp_engine: engine, ..JavascriptOptions::UNOPTIMIZED };
            let artifact = crate::compile_javascript_with_options(source, options).unwrap();
            let expected = format!(
                ";; RegExp engine: {} ({engine:?})",
                if linked { "linked" } else { "omitted" }
            );
            assert!(artifact.wat.contains(&expected), "{source} {engine:?}");
        }
    }

    /// An omitted engine leaves the module, and reaching it anyway is a
    /// clear internal error rather than a trap.
    #[test]
    fn an_omitted_engine_is_absent_and_reports_unsoundness() {
        use crate::{JavascriptOptions, RegExpEngine};
        let compile = |source: &str, engine: RegExpEngine| {
            let options = JavascriptOptions { regexp_engine: engine, ..JavascriptOptions::UNOPTIMIZED };
            crate::compile_javascript_with_options(source, options).unwrap()
        };
        let omitted = compile("print(1);", RegExpEngine::Auto).wasm.len();
        let linked = compile("print(1);", RegExpEngine::Always).wasm.len();
        assert!(linked > omitted + 100_000, "{omitted} omitted, {linked} linked");
        let source = "try { print(new RegExp('a+').exec('baa')[0]); } catch (e) { print(e.message); }";
        let run = |engine| {
            crate::run_program(&compile(source, engine).wasm, Default::default()).unwrap()
        };
        assert_eq!(run(RegExpEngine::Auto).trim(), "aa");
        assert_eq!(run(RegExpEngine::Never).trim(), "RegExp engine not linked; this is an Offscript bug");
    }

    /// A module that can compile source at run time carries the engine
    /// whatever its static source, and cannot be built without it.
    #[test]
    fn dynamic_compilation_forces_the_engine() {
        use crate::{JavascriptOptions, RegExpEngine};
        let compile = |engine: RegExpEngine, dynamic: Option<&str>| {
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        let sources = [
                            include_str!("javascript.js"),
                            crate::ecmascript::SOURCE,
                            include_str!("iterables.js"),
                            include_str!("collections.js"),
                            "print(1);",
                            "__fsDrain();",
                        ];
                        let mut translator =
                            crate::backend::start_scripts(&sources, false, false, true)?;
                        crate::javascript::install(&mut translator)?;
                        crate::ecmascript::install(&mut translator, false)?;
                        let module = &mut translator.module;
                        match dynamic {
                            Some(crate::backend::DYNAMIC_COMPILER_GLOBAL) => {
                                module.globals.insert(
                                    crate::backend::DYNAMIC_COMPILER_GLOBAL.into(),
                                    tarnik_ast::Global {
                                        name: crate::backend::DYNAMIC_COMPILER_GLOBAL.into(),
                                        ty: tarnik_ast::WasmType::I32,
                                        mutable: true,
                                        init: vec![tarnik_ast::WatInstruction::I32Const(0)],
                                    },
                                );
                            }
                            Some(name) => crate::ecmascript::raw(module, name, &[], None, &[], ""),
                            None => {}
                        }
                        let options =
                            JavascriptOptions { regexp_engine: engine, ..JavascriptOptions::UNOPTIMIZED };
                        crate::backend::finish_javascript(translator, options)
                    })
                    .unwrap()
                    .join()
                    .unwrap()
            })
        };
        let linked = |artifact: crate::Artifact| artifact.wat.contains(";; RegExp engine: linked");
        assert!(!linked(compile(RegExpEngine::Auto, None).unwrap()));
        for dynamic in [crate::backend::DYNAMIC_COMPILER_GLOBAL, crate::backend::DYNAMIC_COMPILE_FUNCTION] {
            assert!(linked(compile(RegExpEngine::Auto, Some(dynamic)).unwrap()), "{dynamic}");
            let error = compile(RegExpEngine::Never, Some(dynamic)).err().expect(dynamic);
            assert!(error.to_string().contains("compiles source at run time"), "{error:#}");
        }
    }

    /// Runtime preludes must not name RegExp entry points in ordinary code,
    /// which it compares and never uses as a key.
    #[test]
    fn runtime_preludes_never_name_the_regexp_entry_points() {
        for &source in crate::backend::RUNTIME_SOURCES.iter().chain(crate::web_platform::trusted_sources()) {
            // URL.prototype.search declares a query-string accessor. Mask
            // only that definition so a call to String#search in the same
            // prelude still trips this audit.
            #[cfg(feature = "http")]
            let url = (source == include_str!("http/url.js")).then(|| source.replacen(
                "Object.defineProperty(URL.prototype, 'search',",
                "Object.defineProperty(URL.prototype, 'queryString',",
                1,
            ));
            #[cfg(feature = "http")]
            let source = url.as_deref().unwrap_or(source);
            let scripts = [source];
            let intl = source == crate::intl::SOURCE;
            let found: Vec<_> = analyze_sources(&scripts, Feature::RegExp).unwrap()
                .reasons
                .into_iter()
                .filter(|reason| {
                    matches!(reason, Reason::Literal | Reason::Name("RegExp" | "match" | "matchAll"))
                        || (!intl && *reason == Reason::Name("search"))
                })
                .collect();
            assert!(found.is_empty(), "{found:?} in {}", &source[..source.len().min(80)]);
        }
    }

    #[track_caller]
    fn normalizer_omitted(source: &str) {
        let found = feature_reasons(source, Feature::Normalizer);
        assert!(found.is_empty(), "expected no normalizer use in {source:?}, found {found:?}");
    }

    /// Intl's entry points are triggers, and so are the shared ones that
    /// enumerate names or run unknown code; computed keys and key-reading
    /// reflection are not.
    #[test]
    fn intl_entry_points_are_triggers() {
        for (source, reason) in [
            ("new Intl.NumberFormat('en');", Reason::Name("Intl")),
            ("(1).toLocaleString('de');", Reason::Name("toLocaleString")),
            ("var { toLocaleString } = Number.prototype;", Reason::Name("toLocaleString")),
            ("['b', 'a'].sort((x, y) => x.localeCompare(y));", Reason::Name("localeCompare")),
            ("Object.getOwnPropertyNames(globalThis);", Reason::Name("getOwnPropertyNames")),
            ("eval('1');", Reason::Name("eval")),
        ] {
            let found = feature_reasons(source, Feature::Intl);
            assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
        }
        for source in [
            "print(1);",
            "function f(o, k) { return o[k]; } f({}, 'x');",
            "Reflect.get(globalThis, String.fromCharCode(73));",
            "'a'.normalize(); /x/.test('x');",
        ] {
            assert!(feature_reasons(source, Feature::Intl).is_empty(), "{source:?} should not reach Intl");
        }
    }

    #[track_caller]
    fn normalizer_included(source: &str, reason: Reason) {
        let found = feature_reasons(source, Feature::Normalizer);
        assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
    }

    /// The normalizer's entry points are its own two names; everything the
    /// RegExp analysis forbids as an indirect route is forbidden here too, and
    /// the RegExp entry points and literals are harmless.
    #[test]
    fn normalizer_entry_points_are_triggers() {
        normalizer_included("'a'.normalize('NFD');", Reason::Name("normalize"));
        normalizer_included("'a'.localeCompare('b');", Reason::Name("localeCompare"));
        normalizer_included("var f = String.prototype['normalize'];", Reason::Name("normalize"));
        normalizer_included("var { localeCompare } = String.prototype;", Reason::Name("localeCompare"));
        normalizer_included("var s = `localeCompare`;", Reason::Name("localeCompare"));
        normalizer_included("var o = { normalize() {} };", Reason::Name("normalize"));
        normalizer_included("class A { localeCompare() {} }", Reason::Name("localeCompare"));
        // A prefix of an entry point does not exclude its completion.
        normalizer_included("var k = 'no'; 'a'[k + 'rmalize']('NFC');", Reason::ComputedRead);
        normalizer_included("function f(k) { return 'a'['loc' + k]; }", Reason::ComputedRead);
        normalizer_omitted("'abc'.match(/b/).index; 'abc'.search('b'); new RegExp('a');");
        normalizer_omitted("/x/.test('x'); 'a b'.split(' '); 'abc'.toUpperCase();");
        normalizer_omitted("print(1 + 2); var o = { a: 1 }; o.a;");
        // Reflection and dynamic code reach it without naming it.
        normalizer_included("Object.getOwnPropertyNames(String.prototype);", Reason::Name("getOwnPropertyNames"));
        normalizer_included("Reflect.ownKeys(String.prototype);", Reason::Name("ownKeys"));
        normalizer_included("new Proxy({}, {});", Reason::Name("Proxy"));
        normalizer_included("eval('x');", Reason::Name("eval"));
        normalizer_included("f.constructor('return 1')();", Reason::DynamicCode("call of a constructor property"));
        normalizer_included("function f(k) { return String.prototype[k]; }", Reason::ComputedRead);
        normalizer_included("function f(k) { Reflect.get(String.prototype, k); }", Reason::ComputedRead);
        normalizer_included("print(__fsDrain);", Reason::Name("__fs"));
        // Harmless computed keys stay harmless.
        normalizer_omitted("function f(a) { for (var i = 0; i < a.length; i++) a[i]; }");
        normalizer_omitted("var o = {}; var n = 'x'; o['on' + n] = 1;");
        normalizer_omitted("var o = { a: 1 }; o['a'];");
    }

    #[track_caller]
    fn temporal_omitted(source: &str) {
        let found = feature_reasons(source, Feature::Temporal);
        assert!(found.is_empty(), "expected no Temporal use in {source:?}, found {found:?}");
    }

    #[track_caller]
    fn temporal_included(source: &str, reason: Reason) {
        let found = feature_reasons(source, Feature::Temporal);
        assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
    }

    /// Temporal's entry points are its global and Date.prototype's method;
    /// enumerating reflection and dynamic code reach it, computed keys and
    /// key-reading reflection do not.
    #[test]
    fn temporal_entry_points_are_triggers() {
        temporal_included("Temporal.Now.instant();", Reason::Name("Temporal"));
        temporal_included("var { Instant } = Temporal;", Reason::Name("Temporal"));
        temporal_included("globalThis['Temporal'];", Reason::Name("Temporal"));
        temporal_included("var s = `Temporal`;", Reason::Name("Temporal"));
        temporal_included("new Date(0).toTemporalInstant();", Reason::Name("toTemporalInstant"));
        temporal_included("Object.getOwnPropertyNames(globalThis);", Reason::Name("getOwnPropertyNames"));
        temporal_included("Reflect.ownKeys(globalThis);", Reason::Name("ownKeys"));
        temporal_included("Object.getOwnPropertyDescriptors(globalThis);", Reason::Name("getOwnPropertyDescriptors"));
        temporal_included("new Proxy({}, {});", Reason::Name("Proxy"));
        temporal_included("eval('x');", Reason::Name("eval"));
        temporal_included("Function('return 1')();", Reason::Name("Function"));
        temporal_included("with (o) { x; }", Reason::DynamicCode("with"));
        temporal_included("f.constructor('return 1')();", Reason::DynamicCode("call of a constructor property"));
        temporal_included("print(__fsDrain);", Reason::Name("__fs"));
        // Computed keys and key-reading reflection are not triggers.
        temporal_omitted("function f(o, k) { return o[k]; }");
        temporal_omitted("function f(o, k) { o[k] = 1; delete o[k]; }");
        temporal_omitted("function f(o, k) { return Reflect.get(o, k); }");
        temporal_omitted("function f(o, k) { return Object.getOwnPropertyDescriptor(o, k); }");
        temporal_omitted("var R = Reflect; JSON.stringify(x, keys);");
        // Nor are the other features' entry points.
        temporal_omitted("/x/.test('x'); 'abc'.match(/b/); 'a'.normalize(); new Date(0).getTime();");
        temporal_omitted("print(1 + 2); var o = { a: 1 }; o.a;");
    }

    /// Programs that cannot reach Temporal carry none of it; the WAT says
    /// which. (Running them is left to tests/js/temporal-*.js: executing
    /// whole modules here costs a gigabyte of compilation each.)
    #[test]
    fn temporal_is_linked_only_where_reachable() {
        for (source, linked) in [("print(1);", false), ("print(typeof Temporal);", true)] {
            let artifact = std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn(move || {
                    crate::compile_javascript_with_options(source, crate::JavascriptOptions::UNOPTIMIZED).unwrap()
                })
                .unwrap()
                .join()
                .unwrap();
            let header = if linked { ";; Temporal: linked" } else { ";; Temporal: omitted" };
            assert!(artifact.wat.contains(header), "{source}");
            assert_eq!(artifact.wat.contains("fs-temporal:"), linked, "{source}");
            assert_eq!(artifact.wat.contains("offscript:temporal"), linked, "{source}");
        }
    }

    #[test]
    fn the_test262_bootstrap_cannot_reach_the_normalizer() {
        normalizer_omitted(include_str!("../scripts/test262-bootstrap.js"));
    }

    /// The two analyses are independent: each program is judged by its own
    /// entry points.
    #[test]
    fn features_are_decided_independently() {
        let scripts = ["'abc'.search('b');", "print('x'.normalize());"];
        assert!(may_use_regexp(&scripts));
        assert!(may_use_normalizer(&scripts));
        let scripts = ["'abc'.search('b');"];
        assert!(may_use_regexp(&scripts));
        assert!(!may_use_normalizer(&scripts));
        let scripts = ["print('x'.localeCompare('y'));"];
        assert!(!may_use_regexp(&scripts));
        assert!(may_use_normalizer(&scripts));
    }

    /// The preludes and the runtime's globals never call the normalizer's
    /// entry points, so only the program's own scripts need analysis.
    /// Intl's layer names `localeCompare` only to replace it with its
    /// collator, which does not use the normalizer.
    #[test]
    fn runtime_preludes_never_name_the_normalizer_entry_points() {
        for source in crate::backend::RUNTIME_SOURCES.iter().chain(crate::web_platform::trusted_sources()) {
            let scripts = [*source];
            let intl = *source == crate::intl::SOURCE;
            let found: Vec<_> = analyze_sources(&scripts, Feature::Normalizer).unwrap()
                .reasons
                .into_iter()
                .filter(|reason| {
                    *reason == Reason::Name("normalize") || (!intl && *reason == Reason::Name("localeCompare"))
                })
                .collect();
            assert!(found.is_empty(), "{found:?} in {}", &source[..source.len().min(80)]);
        }
    }

    /// The decision covers the program but not the preludes, and the option
    /// overrides it.
    #[test]
    fn compilation_links_the_normalizer_as_decided() {
        use crate::{JavascriptOptions, Normalizer};
        for (source, choice, linked) in [
            ("print(1);", Normalizer::Auto, false),
            ("print('abc'.search('b'));", Normalizer::Auto, false),
            ("print('abc'.normalize());", Normalizer::Auto, true),
            ("print('a'.localeCompare('b'));", Normalizer::Auto, true),
            ("print(1);", Normalizer::Always, true),
            ("print('abc'.normalize());", Normalizer::Never, false),
        ] {
            let options = JavascriptOptions { normalizer: choice, ..JavascriptOptions::UNOPTIMIZED };
            let artifact = crate::compile_javascript_with_options(source, options).unwrap();
            let expected = format!(
                ";; Unicode normalizer: {} ({choice:?})",
                if linked { "linked" } else { "omitted" }
            );
            assert!(artifact.wat.contains(&expected), "{source} {choice:?}");
        }
    }

    /// An omitted normalizer leaves the module, and reaching it anyway is a
    /// clear internal error rather than a trap; the RegExp engine is
    /// unaffected.
    #[test]
    fn an_omitted_normalizer_is_absent_and_reports_unsoundness() {
        use crate::{JavascriptOptions, Normalizer, RegExpEngine};
        let compile = |source: &str, choice: Normalizer| {
            let options = JavascriptOptions {
                normalizer: choice,
                regexp_engine: RegExpEngine::Always,
                ..JavascriptOptions::UNOPTIMIZED
            };
            crate::compile_javascript_with_options(source, options).unwrap()
        };
        let omitted = compile("print(1);", Normalizer::Auto).wasm.len();
        let linked = compile("print(1);", Normalizer::Always).wasm.len();
        assert!(linked > omitted + 100_000, "{omitted} omitted, {linked} linked");
        let source = "try { print('e\\u0301'.normalize() === '\\u00e9'); } catch (e) { print(e.message); }";
        let run = |choice| crate::run_program(&compile(source, choice).wasm, Default::default()).unwrap();
        assert_eq!(run(Normalizer::Auto).trim(), "true");
        assert_eq!(run(Normalizer::Never).trim(), "Unicode normalizer not linked; this is an Offscript bug");
        // The regex engine still works without the normalizer.
        let source = "print(new RegExp('a+').exec('baa')[0]);";
        assert_eq!(
            crate::run_program(&compile(source, Normalizer::Never).wasm, Default::default()).unwrap().trim(),
            "aa"
        );
    }

}
