//! Opt-in body summaries. The syntax-only handler emits flat scope facts for
//! its closed grammar; unsupported bodies use the enclosing full parser.
//! The explicit AST-summary mode retains bounded scratch validation.
//! Deferred interiors are evicted before reachable emission.
use super::deferred::{Leaf, PreparedBody};
use super::PlacementBodies;
use crate::function_catalog::{FunctionCatalog, Kind};
use foldhash::HashMap as FastMap;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use oxc_span::{GetSpan, Span};

#[cfg(test)]
mod scratch_tests {
    #[test]
    fn syntax_only_bodies_never_build_scratch_ast_or_semantics() {
        let source = r#"
            function objects(input) {
                return {input, ...extra, key: external, ['computed']: table.value,
                    [input]: other, 42: input, 'quoted': input, __proto__: null};
            }
            function optionalChains(input) {
                return [input?.field, input?.[key], input?.(argument),
                    input?.method(argument).field, input.method?.(argument),
                    delete input?.field, delete input.field,
                    (input?.field).other, new C()?.field];
            }
            const methods = { read(input) { return input?.field + outside; },
                get value() { return external; }, set value(input) { external = input; } };
            class Plain { read(input) { return input + outside + this.offset; } }
            function templates(input) {
                return [`plain`, `value=${input}`, `${input?.value}:${outside}`, `nested=${`v=${input}`}`];
            }
            function nullish(input) {
                input ??= fallback;
                return [input ?? missing ?? other, (input || other) ?? fallback,
                    input ?? (other && last), (input ?? other) || last];
            }
            function labels(input) {
                exit: { if (input) break exit; input++; }
                again: while (input) { if (--input) continue again; break again; }
                return input;
            }
            function exceptions(input) {
                try { if (input) throw input; }
                catch (error) { return () => error + outside; }
                finally { cleanup(); }
                try { return input; } finally { cleanup(); }
            }
            function optionalCatch(input) { try { return input; } catch { return outside; } }
            function entries(input) {
                for (let [key, value] of input) { use(key, value); }
                for (var [first,, third,] of input) { use(first, third); }
                return () => first;
            }
            function constructors(C, a) {
                return [new C, new C(a), new C.member(a).value,
                    new (a ? C : D)(...values), new new C()()];
            }
            function lexicalBlocks(a) {
                if (a) { const x = source; let y = x; a += y; }
                else { let z = other; a += z; }
                return a + outside;
            }
            function lexicalLoops(array) {
                var total = 0;
                for (const value of array) { total += value; }
                for (let i = 0; i < array.length; i++) total += array[i];
                for (const key in table) total += table[key];
                return total;
            }
            function switches(a) {
                switch (a) {
                    case 0: const x = outside; a += x; break;
                    case 1: a++; break;
                    default: a += other;
                }
                return a;
            }
            function shadowFactory(seed) {
                let value = seed;
                { let value = seed + 10; return () => value + outside; }
            }
            function relational(a) { return a >= minimum && (a >> shift) !== 0 && a >>> shift; }
            function ordinary(a) {
                'custom directive'; 'use strict';
                var local = a + outside * 2;
                let value = table.field;
                const step = 1;
                if (local > 0) { value += local; } else value = other;
                while (local) { local--; if (!local) break; continue; }
                for (var i = 0; i < 2; i++) value += i;
                do { value++; } while (value < 3)
                return [value, 'field' in table, this.offset, typeof missing, arguments[0]];
            }
            const arrow = (a) => { var x = a; shared = x; return shared; };
            // Unsupported bodies keep full grammar and context validation.
            function fallbackRegex(input) { return /a+/.test(input); }
            function fallbackTarget() { return new.target; }
            const anonymous = function () { return 42; };
            function factory(seed) {
                let local = seed;
                function update(value) { local += value; return local; }
                var read = function () { return local; };
                return [update, read];
            }
            function arrowFactory(seed) {
                let local = seed;
                return delta => { local += delta; return () => local + this.offset + arguments[0]; };
            }
        "#;
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
            .with_options(oxc_parser::ParseOptions {
                preparse_function_body: Some(|_| panic!("AST/semantic fallback for syntax-only body")),
                preparse_syntax_only: true,
                ..crate::early_errors::options(Default::default())
            }).parse();
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.preparsed_functions.len(), 30);
        assert_eq!(parsed.preparsed_syntax_only, 30);
        let checked = crate::early_errors::semantics(Default::default())
            .with_preparsed_scopes(&parsed.preparsed_scopes).build(&parsed.program);
        assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
        let eager = inspect(source, false);
        let syntax = inspect(source, true);
        assert!(eager.3 && syntax.3);
        assert_eq!(syntax.0, eager.0, "capture and context facts");
        assert_eq!(syntax.1, eager.1, "static-name ABI");
    }

    #[test]
    fn syntax_only_bodies_preserve_early_errors_and_rewind() {
        for source in [
            "function f() { return {__proto__: null, '__proto__': other}; }",
            "function f() { return {x = 1}; }",
            "function f() { return new +C; }",
            "function f() { return new C?.field; }",
            "function f() { return a?.field = value; }",
            "function f() { return a?.field.other += value; }",
            "function f() { return a?.field++; }",
            "function f() { return ++a?.field; }",
            "function f() { return (a?.field) = value; }",
            "function f() { return a?.field`template`; }",
            "function f() { return new C++; }",
            "function f() { return new C(,...args); }",
            "function f() { return call(,...args); }",
            "function f() { for (async of list) {} }",
            "function f() { for (const x;;) {} }",
            "function f() { for (let x = 1 of list) {} }",
            "function f() { for (let [x, x] of list) {} }",
            "function f() { for (let [x] = list of list) {} }",
            "function f() { for (let [x];;) {} }",
            "function f() { for (var [x], y of list) {} }",
            "function f() { for (const [x] of list) { var x; } }",
            "function f() { for (var x, y in list) {} }",
            "function f() { for (a + b of list) {} }",
            "function f() { if (a) { const x = 1; const x = 2; } }",
            "function f() { for (let x of list) { var x; } }",
            "function f() { while (a) let x; }",
            "function f() { switch (x) { case 1: continue; } }",
            "function f() { switch (x) { default: ; default: ; } }",
            "function f() { switch (x) { let x; } }",
            "function f() { switch (x) { case 1: let y; case 2: let y; } }",
            "function f(a) { let a; }",
            "function f() { let x; var x; }",
            "function f() { var x; const x = 1; }",
            "function f() { const x; }",
            "function f() { if (a) let x; }",
            "function f() { if (a) var x; let x; }",
            "function f() { while (a) { continue missing; } }",
            "function f() { break; }",
            "function f() { return a + b = c; }",
            "function f() { return a ** b **; }",
            "function f() { return -a ** b; }",
            "function f() { return a ?? b || c; }",
            "function f() { return a || b ?? c; }",
            "function f() { return a ?? b && c; }",
            "function f() { return a && b ?? c; }",
            "function f() { label: { continue label; } }",
            "function f() { label: { break absent; } }",
            "function f() { label: { label: while (a) {} } }",
            "function f() { label: let x; }",
            "function f() { try {} }",
            "function f() { try {} catch () {} }",
            "function f() { try {} catch (error) { let error; } }",
            "function f() { 'use strict'; try {} catch (arguments) {} }",
            "function f() { try {} finally return 1; }",
            "function f() { label: { function g() { break label; } } }",
            "function f() { return a?.b = c; }",
            "function f() { throw\n1; }",
            "function f() { let x = 1, x = 2; }",
            "function f() { return [1 2]; }",
            "function f() { return f(a b); }",
            "function f() { return \\u0069f; }",
            "function f() { 'use strict'; arguments = 1; }",
            "function f() { 'use strict'; var eval; }",
            "function f(implements) { 'use strict'; return 1; }",
            "function f(a, a) { 'use strict'; return 1; }",
            "function f() { '\\1'; 'use strict'; return 1; }",
            "function f() { 'use strict'; return 08; }",
            "function f() { 'use strict'; return delete local; }",
            "function f() { let inner; function inner() {} }",
            "function f() { function inner() {} const inner = 1; }",
            "function f() { function inner(a) { let a; } }",
            "function f() { function inner(a, a) { 'use strict'; } }",
            "function f() { return x + y => y; }",
            "function f() { return x => {} + 1; }",
            "function f() { return x => {} ? y : z; }",
            "function f() { return (() => {}()); }",
            "function f() { return (x)\n=> x; }",
            "function f() { return (x, x) => x; }",
            "function f() { for (x in y; ; ) {} }",
            "function f() { for (var x = y in z; ; ) {} }",
            "function f() { for (;;) { continue missing; } }",
            "function f() { for (var x = 0; x < 1; x++) { let x; let x; } }",
            "class C { field = () => { return arguments; }; }",
            "class C { static { (() => { return arguments; })(); } }",
        ] {
            assert!(!inspect(source, false).3, "invalid baseline: {source}");
            assert!(!inspect(source, true).3, "omitted early error: {source}");
        }
        for body in [
            "if (input) { let x = input; use(x); } return x;",
            "use(x); if (input) { let x = input; use(x); } return 1;",
            "if (input) { let x = input; } else { let x = other; } return input;",
            "if (input) { let x = input; return () => x; } return input;",
            "let x = input; if (input) { let x = other; use(x); } return x;",
            "for (let x of list) use(x); return x;",
            "for (let x of list) { const y = x; use(y); } return input;",
            "for (var x in table) use(x); return x;",
            "for (input of list) use(input); return input;",
            "return {__proto__: null, ['__proto__']: input, input};",
            "return new (input => input)(other).field;",
            "switch (x) { case 1: let x; use(x); } return input;",
            "while (input) { switch (input) { case 1: continue; default: break; } break; } return input;",
            "{ function block() { return input; } } return block;",
            "if (input) function block() { return input; } return block;",
            "switch (input) { case 1: function block() { return input; } } return block;",
            "return /x/.test(input);", "return object?.field ?? 1;",
            "return { value: input };", "return `hello ${input}`;",
            "return new Date();", "return new.target;",
            "for (let x of list) total += x; return total;",
            "try { return input(); } catch (e) { return e; }",
            "return () => input;", "return function named() { return named; };",
            "return '\\u0061';", "return 010;", "return eval('input');",
            "if (input) { let x = input; return x; }",
            "for ((input in table); false; ) {} return input;",
            "for (var i = 0, j = 1; i < j; i++) input += i; return input;",
            "for (;;) { break; } return input;",
            "class C { field = function () { return arguments; }; } return C;",
            "class C { method() { return () => { return arguments; }; } } return C;",
            "class C { [(() => { return arguments; })()] = 1; } return C;",
        ] {
            let source = format!("function f() {{ {body} }} function after() {{ return other + 1; }}");
            let eager = inspect(&source, false);
            let syntax = inspect(&source, true);
            assert!(eager.3 && syntax.3, "fallback rejected: {body}");
            assert_eq!(syntax.0, eager.0, "rewind capture facts: {body}");
            assert_eq!(syntax.1, eager.1, "rewind names: {body}");
        }
    }

    #[test]
    fn syntax_only_expression_precedence_matches_full_grammar() {
        let expressions = [
            "`plain`", "`${x}`", "`x=${x} y=${y}`", "x\n`template`", "x?.y\n`template`",
            "x?.y", "x?.[y]", "x?.(y)", "x?.y.z", "(x?.y).z", "new x?.y",
            "x", "x.y", "x[y]", "(x)", "x+y", "x,y", "x?y:z", "x=y", "[x,y]",
            "()=>x", "x=>x", "()=>{}", "(x)=>x", "(x,y)=>x+y", "++x", "x++", "-x", "(x=>x)",
            "new x", "new x(y)", "new x.y(z)", "new new x()()", "new +x", "new x++",
            "{x}", "{x:y}", "{[x]:y}", "x>>>y", "x>=y", "x>>=y",
        ];
        for left in expressions {
            for right in expressions {
                for op in ["+", "*", "&&", "||=", "=", "==", "??", "**"] {
                    let source = format!("function f(x,y,z) {{ return {left} {op} {right}; }}");
                    let eager = inspect(&source, false);
                    let syntax = inspect(&source, true);
                    assert_eq!(syntax.3, eager.3, "validity: {source}");
                    if eager.3 {
                        assert_eq!(syntax.0, eager.0, "capture facts: {source}");
                        assert_eq!(syntax.1, eager.1, "static names: {source}");
                    }
                }
            }
        }
    }

    #[test]
    fn syntax_only_subtree_catalog_matches_eager() {
        let mut sources = vec![
            include_str!("../../tests/js/tier0-preparse-subtrees.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-syntax-leaf.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-data-loops.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-summary-reuse.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-lexical-scopes.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-optional-chains.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-templates.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-methods.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-labels-nullish.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-try.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-array-heads.js").to_owned(),
            "function outer(a) { var a; var alias; function alias() { return a; } function read() { return alias; } const b = 1; let c = 2; return [read, () => a + b + c]; }".to_owned(),
            "var outer = (a) => { let b = a; return (c) => (d) => { b += c + d; return b + this.offset; }; };".to_owned(),
        ];
        if let Some(path) = std::env::var_os("FERROSCRIPT_SYNTAX_ONLY_ORACLE_SOURCE") {
            sources.push(std::fs::read_to_string(path).unwrap());
        }
        for source in sources {
            let eager = inspect(&source, false);
            let syntax = inspect(&source, true);
            assert!(eager.3 && syntax.3);
            assert_eq!(syntax.0.len(), eager.0.len());
            for (actual, expected) in syntax.0.iter().zip(&eager.0) {
                assert_eq!(actual, expected, "function capture/storage metadata");
            }
            assert_eq!(syntax.1, eager.1, "static-name ABI");
            eprintln!("syntax-only catalog oracle: {} functions, {} summarized, {} AST-free", syntax.0.len(), syntax.2, syntax.4);
        }
    }

    fn inspect(source: &str, scratch: bool) -> (Vec<(String, Vec<String>, Vec<String>, bool, bool)>, Vec<Vec<u16>>, usize, bool, usize) {
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
            .with_options(oxc_parser::ParseOptions {
                preparse_function_body: scratch.then_some(super::summarize_function),
                preparse_syntax_only: scratch,
                ..crate::early_errors::options(Default::default())
            }).parse();
        if !parsed.diagnostics.is_empty() { return (Vec::new(), Vec::new(), 0, false, 0); }
        let checked = crate::early_errors::semantics(Default::default()).with_preparsed_scopes(&parsed.preparsed_scopes).build(&parsed.program);
        if !checked.diagnostics.is_empty() { return (Vec::new(), Vec::new(), 0, false, 0); }
        let (catalog, mut names) = crate::function_catalog::FunctionCatalog::build_with_preparsed(source, &parsed.program, checked.semantic.scoping(), &parsed.preparsed_scopes);
        names.include_preparsed(parsed.preparsed_names);
        let (names, _) = names.into_names(&catalog);
        let mut decoded_names = Vec::with_capacity(names.len());
        names.for_each(|units, _| decoded_names.push(units.to_vec()));
        let facts = catalog.functions.iter().map(|f| {
            let mut captures: Vec<_> = catalog.captures[f.captures.start as usize..f.captures.end as usize].iter().map(|c| catalog.name(c.name).to_owned()).collect();
            captures.sort();
            let mut bindings: Vec<_> = catalog.bindings.iter().filter(|b| b.scope == f.scope && b.captured)
                .map(|b| format!("{}:mutable={}:parameter={}:storage={:?}", catalog.name(b.name), b.mutable, b.parameter, b.storage)).collect();
            bindings.sort();
            let name = f.name.map(|name| catalog.name(name).to_owned()).unwrap_or_else(|| format!("anonymous@{:?}", f.start));
            (format!("{name}:{:?}:strict={}:arguments={}/{}/{}", f.kind, f.strict, f.implicit_arguments, f.needs_arguments, f.captured_arguments), captures, bindings, f.needs_this, f.new_target)
        }).collect();
        (facts, decoded_names, parsed.preparsed_functions.len(), true, parsed.preparsed_syntax_only)
    }

    #[test]
    fn scratch_summaries_preserve_leaf_capture_facts() {
        let source = r#"
            function factory(seed) {
                let shared = seed;
                function bump(delta) { var local = delta * 2; shared += local; return shared + this.offset; }
                function reader() { const key = 'value'; return shared + table[key] + ('field' in table) + table.method; }
                function target() { return new.target; }
                function argumentsRead(a) { arguments[0] = a + 1; return a; }
                function nestedLayout(a) { { let shared = a; a += shared; } return shared; }
                return [bump, reader, target, argumentsRead, nestedLayout];
            }
        "#;
        let eager = inspect(source, false);
        let scratch = inspect(source, true);
        assert!(eager.3 && scratch.3);
        assert!(scratch.2 >= 4, "nontrivial leaves were not summarized");
        assert_eq!(scratch.0, eager.0, "captures, captured bindings and lexical context");
        assert_eq!(scratch.1, eager.1, "static property/name prefix");
    }

    #[test]
    fn scratch_summaries_preserve_early_errors_and_fallbacks() {
        for source in [
            "function unused(a) { let a; }",
            "function unused() { let x; let x; }",
            "function unused(a, a) { 'use strict'; }",
            "function unused() { '\\7'; 'use strict'; }",
            "'use strict'; function unused() { return 010; }",
            "function unused() { break missing; }",
            "function unused() { return /(/; }",
            "class C { m() { return function unused() { return this.#missing; }; } }",
            "function unused() { return 1 2; }",
        ] {
            assert!(!inspect(source, false).3, "invalid baseline: {source}");
            assert!(!inspect(source, true).3, "omitted early error: {source}");
        }
        for source in [
            "function sloppy(a, a) { return a + 1; }",
            "function sloppy() { return 010; }",
            "function dynamic() { return eval('1'); }",
            "function nested() { return () => { return 1; }; }",
            "class C { #x; m() { return () => this.#x; } }",
        ] {
            assert!(inspect(source, true).3, "fallback rejected valid code: {source}");
        }
        let source = format!("function large() {{ return '{}'; }} function after() {{ return outside + 1; }}", "x".repeat(33 * 1024));
        let scratch = inspect(&source, true);
        assert!(scratch.3);
        assert_eq!(scratch.2, 1, "budget fallback must not lose the next function");
    }

    #[test]
    fn scratch_summaries_evict_nested_functions_and_arrows() {
        let source = r#"
            function outer(seed) {
                var before = seed;
                function middle(delta) {
                    let local = before + delta;
                    return () => { const step = 2; return () => local += step; };
                }
                const read = () => before;
                return [middle, read];
            }
            var factory = (seed) => { let local = seed; return () => local++; };
        "#;
        let eager = inspect(source, false);
        let scratch = inspect(source, true);
        assert!(eager.3 && scratch.3);
        assert_eq!(scratch.2, 7, "parents and concise arrows must be summarized together");
        assert_eq!(scratch.0, eager.0);
        assert_eq!(scratch.1, eager.1);
        for source in [
            "function cold() { return () => { let x; let x; }; }",
            "function cold() { function inner(a) { let a; } }",
            "function cold() { return () => { break missing; }; }",
            "function cold() { return () => { '\\7'; 'use strict'; }; }",
            "function cold() { return () => /(/; }",
        ] {
            assert!(!inspect(source, true).3, "cold subtree early error: {source}");
        }
    }
}

/// Full grammar has already run in the parser's bounded scratch arena. Check
/// semantic early errors before replacing this subtree by declaration/free-use
/// witnesses. Strict validation is deliberately conservative: a strict-only
/// failure retries the original eager path, where enclosing strictness is known.
pub(super) fn summarize_function(program: &Program<'_>) -> Option<oxc_parser::FunctionBodySummary> {
    let (facts, size) = match program.body.first()? {
        Statement::FunctionDeclaration(f) => (super::deferred::scratch_function(f)?, f.span.size()),
        Statement::ExpressionStatement(s) => match &s.expression {
            Expression::FunctionExpression(f) => (super::deferred::scratch_function(f)?, f.span.size()),
            Expression::ArrowFunctionExpression(f) => (super::deferred::scratch_arrow(f)?, f.span.size()),
            _ => return None,
        },
        _ => return None,
    };
    let checked = crate::early_errors::semantics(crate::early_errors::Context { strict: true, ..Default::default() })
        .with_reusable_scoping(crate::preparation_memory::scoping(size as usize))
        .with_stats(oxc_semantic::Stats::new(0, 16, 32, 64)).build(program);
    if !checked.diagnostics.is_empty() { return None; }
    let scoping = crate::preparation_memory::Scopes::new(checked.semantic.into_scoping());
    let scopes = &scoping;
    facts.finish(scopes, program.source_text)
}

/// Computed creation keys that need enclosing grammar context keep the existing
/// eager representation. These rare scripts retry before any scope/emission
/// work; no skeletal body can reach that fallback's eager emitter.
pub(super) fn contextual_summary<'a>(program: &'a Program<'a>, summaries: &[(Span, usize, bool)]) -> bool {
    contextual_fragments(Some(program), None, summaries)
}

pub(super) fn contextual_statement<'a>(statement: &'a Statement<'a>, summaries: &[(Span, usize, bool)]) -> bool {
    contextual_fragments(None, Some(statement), summaries)
}

fn contextual_fragments<'a>(program: Option<&'a Program<'a>>, statement: Option<&'a Statement<'a>>, summaries: &[(Span, usize, bool)]) -> bool {
    struct Keys<'s> { summaries: &'s [(Span, usize, bool)], contextual: bool }
    impl Keys<'_> {
        fn contains_summary(&self, span: Span) -> bool {
            if self.contextual { return false; }
            let at = self.summaries.partition_point(|(summary, ..)| summary.start < span.start);
            self.summaries.get(at).is_some_and(|(summary, ..)| summary.end <= span.end)
        }
    }
    impl<'a> Visit<'a> for Keys<'_> {
        #[inline(never)]
        fn visit_statement(&mut self, statement: &Statement<'a>) {
            if self.contextual { return; }
            // Only creation sites of summarized functions can require a retry.
            // Ordinary expression trees and already-eager bodies need no scan.
            if let Statement::FunctionDeclaration(function) = statement
                && function.body.as_ref().is_some_and(|body| body.statements.is_empty())
            {
                // Cold leaves usually have no statements. Their parameter
                // initializers can still contain contextual creation keys.
                self.visit_formal_parameters(&function.params);
            } else if self.contains_summary(statement.span()) {
                walk::walk_statement(self, statement);
            }
        }
        #[inline(never)]
        fn visit_expression(&mut self, expression: &Expression<'a>) {
            if self.contains_summary(expression.span()) { walk::walk_expression(self, expression); }
        }
        fn visit_with_statement(&mut self, statement: &WithStatement<'a>) {
            // Scope packets cannot represent dynamic with-object resolution.
            // Keep complete syntax so the guarded emitter preserves its scope.
            let body = statement.body.span();
            let at = self.summaries.partition_point(|(span, ..)| span.start < body.start);
            self.contextual |= self.summaries.get(at).is_some_and(|(span, ..)| span.end <= body.end);
            walk::walk_with_statement(self, statement);
        }
        fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
            if method.computed && method.key.as_expression().is_some_and(|key| !super::deferred::standalone_key(key)) {
                self.contextual |= self.summaries.binary_search_by_key(&method.value.span.start, |(span, ..)| span.start).is_ok();
            }
            walk::walk_method_definition(self, method);
        }
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            if property.computed && property.key.as_expression().is_some_and(|key| !super::deferred::standalone_key(key)) {
                if let Expression::FunctionExpression(f) = &property.value {
                    self.contextual |= self.summaries.binary_search_by_key(&f.span.start, |(span, ..)| span.start).is_ok();
                }
            }
            walk::walk_object_property(self, property);
        }
    }
    if summaries.is_empty() { return false; }
    let mut keys = Keys { summaries, contextual: false };
    if let Some(program) = program { keys.visit_program(program); }
    if let Some(statement) = statement { keys.visit_statement(statement); }
    keys.contextual
}

pub(super) fn plans<'a>(program: &'a Program<'a>, scopes: &oxc_semantic::Scoping, catalog: &FunctionCatalog) -> FastMap<u32, Leaf> {
    struct Plans<'s> {
        scopes: &'s oxc_semantic::Scoping,
        catalog: &'s FunctionCatalog,
        leaves: FastMap<u32, Leaf>,
        has_children: Vec<bool>,
        contextual_key: Option<u32>,
    }
    impl<'a> Visit<'a> for Plans<'_> {
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            let previous = self.contextual_key;
            self.contextual_key = if property.computed && property.key.as_expression()
                .is_some_and(|key| !super::deferred::standalone_key(key)) {
                match &property.value { Expression::FunctionExpression(f) => Some(f.span.start), _ => None }
            } else { None };
            walk::walk_object_property(self, property);
            self.contextual_key = previous;
        }
        fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            let id = self.catalog.scopes[f.scope_id.get().unwrap().index()].function;
            let facts = &self.catalog.functions[id as usize];
            // Methods can need creation-key context. Keep the established path.
            if self.contextual_key != Some(f.span.start) && !self.has_children[id as usize] && !facts.method && !matches!(facts.kind, Kind::BaseConstructor | Kind::DerivedConstructor) {
                if let Ok(PreparedBody::Leaf(leaf)) = super::deferred::function_plan(f, self.scopes, self.catalog, 0, false) {
                    self.leaves.insert(f.span.start, leaf);
                }
            }
            walk::walk_function(self, f, flags);
        }
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            let id = self.catalog.scopes[f.scope_id.get().unwrap().index()].function;
            if !self.has_children[id as usize] && matches!(f.body, ArrowFunctionBody::FunctionBody(_)) {
                if let Ok(PreparedBody::Leaf(leaf)) = super::deferred::arrow_plan(f, self.scopes, self.catalog) {
                    self.leaves.insert(f.span.start, leaf);
                }
            }
            walk::walk_arrow_function_expression(self, f);
        }
    }
    let mut has_children = vec![false; catalog.functions.len()];
    for f in &catalog.functions { if let Some(parent) = f.parent { has_children[parent as usize] = true; } }
    let mut plans = Plans { scopes, catalog, leaves: FastMap::default(), has_children, contextual_key: None };
    plans.visit_program(program);
    plans.leaves
}

pub(super) fn strip(program: &mut Program<'_>, plans: &FastMap<u32, Leaf>) {
    struct Strip<'s>(&'s FastMap<u32, Leaf>);
    impl<'a> VisitMut<'a> for Strip<'_> {
        fn visit_function(&mut self, f: &mut Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            if self.0.contains_key(&f.span.start) {
                // Keep directives, parameter expressions, spans and semantic IDs.
                f.body.as_mut().unwrap().statements.clear();
            } else { walk_mut::walk_function(self, f, flags); }
        }
        fn visit_arrow_function_expression(&mut self, f: &mut ArrowFunctionExpression<'a>) {
            if self.0.contains_key(&f.span.start) {
                if let ArrowFunctionBody::FunctionBody(body) = &mut f.body { body.statements.clear(); }
            } else { walk_mut::walk_arrow_function_expression(self, f); }
        }
    }
    Strip(plans).visit_program(program);
}

pub(super) struct Accounting {
    arena: usize,
    arena_capacity: usize,
    source_bytes: usize,
    semantic: usize,
    semantic_arena: (usize, usize),
    scope_payloads: Vec<usize>,
    packed_scopes: usize,
    allocations: Vec<(Span, usize)>,
    references: Vec<usize>,
}
impl Accounting {
    pub fn new<'a>(arena: &oxc_allocator::Allocator, scopes: &oxc_semantic::Scoping, catalog: &FunctionCatalog, allocations: &[(Span, usize)], program: &'a Program<'a>, packets: &'a [oxc_ast::preparse::ScopeSummary<'a>], packet_capacity: usize) -> Self {
        struct Refs<'s, 'a> { catalog: &'s FunctionCatalog, owner: usize, counts: Vec<usize>, packets: &'a [oxc_ast::preparse::ScopeSummary<'a>] }
        impl<'a> Visit<'a> for Refs<'_, 'a> {
            fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
                if let Ok(index) = self.packets.binary_search_by_key(&body.span.start, |s| s.span.start) {
                    self.counts[self.owner] += self.packets[index].references.len();
                    walk::walk_function_body(self, body);
                } else { walk::walk_function_body(self, body); }
            }
            fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
                let owner = self.owner;
                self.owner = self.catalog.scopes[f.scope_id.get().unwrap().index()].function as usize;
                walk::walk_function(self, f, flags);
                self.owner = owner;
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                let owner = self.owner;
                self.owner = self.catalog.scopes[f.scope_id.get().unwrap().index()].function as usize;
                walk::walk_arrow_function_expression(self, f);
                self.owner = owner;
            }
            fn visit_identifier_reference(&mut self, _: &IdentifierReference<'a>) { self.counts[self.owner] += 1; }
        }
        let mut refs = Refs { catalog, owner: 0, counts: vec![0; catalog.functions.len()], packets };
        refs.visit_program(program);
        let mut allocations = allocations.to_vec();
        allocations.sort_unstable_by_key(|(span, _)| (span.start, std::cmp::Reverse(span.end)));
        let packed_scopes = packet_capacity * size_of::<oxc_ast::preparse::ScopeSummary<'_>>()
            + packets.iter().map(|p| p.declarations.capacity() * p.declarations.first().map_or(0, std::mem::size_of_val)
                + p.references.capacity() * size_of::<(IdentifierReference<'_>, oxc_syntax::reference::ReferenceFlags)>()).sum::<usize>();
        Self { arena: arena.used_bytes(), arena_capacity: arena.capacity(), source_bytes: program.source_text.len(), semantic: scopes.capacity_bytes(), semantic_arena: scopes.arena_bytes(), scope_payloads: scopes.scope_payload_sizes(), packed_scopes, allocations, references: refs.counts }
    }
    pub(super) fn include_regions(&mut self, used: usize, capacity: usize) {
        self.arena += used;
        self.arena_capacity += capacity;
    }

    pub fn report(&self, scoping: &super::EmissionScopes<'_>, catalog: &FunctionCatalog, bodies: &super::direct::Bodies, root: &super::Body) {
        let deferred: Vec<_> = catalog.functions.iter().enumerate().map(|(i, _)|
            i != 0 && bodies.get(&(i as u32)).is_none_or(PreparedBody::deferred)).collect();
        let mut ranges: Vec<_> = catalog.functions.iter().enumerate().filter(|(i, _)| deferred[*i])
            .map(|(_, f)| (f.start.byte, f.end.byte)).collect();
        ranges.sort_unstable_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
        let mut union = Vec::<(u32, u32)>::new();
        for (start, end) in ranges {
            if let Some(last) = union.last_mut().filter(|last| start < last.1) { last.1 = last.1.max(end); }
            else { union.push((start, end)); }
        }
        let mut largest = Vec::new();
        let mut bytes = 0;
        let mut end = 0;
        for &(span, allocation) in &self.allocations {
            if span.start < end { continue; }
            let at = union.partition_point(|&(_, end)| end <= span.start);
            if union.get(at).is_some_and(|&(start, end)| start <= span.start && end >= span.end) {
                bytes += allocation;
                largest.push((span.start, span.end, allocation));
                end = span.end;
            }
        }
        largest.sort_unstable_by_key(|&(_, _, bytes)| std::cmp::Reverse(bytes));
        largest.truncate(12);
        let mut body_bytes = body_capacity(root);
        let mut full_bodies = 0;
        for body in bodies.values().filter_map(PreparedBody::full) {
            body_bytes += body_capacity(body);
            full_bodies += 1;
        }
        let included: Vec<_> = catalog.scopes.iter().map(|s| deferred[s.function as usize]).collect();
        let semantic_payload: usize = self.scope_payloads.iter().zip(&included).filter(|(_, include)| **include).map(|(bytes, _)| bytes).sum();
        let total_semantic_payload: usize = self.scope_payloads.iter().sum();
        let references: usize = self.references.iter().enumerate().filter(|(i, _)| deferred[*i]).map(|(_, n)| n).sum();
        let scopes = catalog.scopes.iter().filter(|s| deferred[s.function as usize]).count();
        let bindings = catalog.bindings.iter().filter(|b| deferred[catalog.scopes[b.scope as usize].function as usize]).count();
        let catalog_bytes = catalog.functions.capacity() * size_of::<crate::function_catalog::Function>()
            + catalog.scopes.capacity() * size_of::<crate::function_catalog::Scope>()
            + catalog.bindings.capacity() * size_of::<crate::function_catalog::Binding>()
            + catalog.captures.capacity() * size_of::<crate::function_catalog::Capture>()
            + catalog.scope_bindings.capacity() * size_of::<u32>()
            + catalog.names.capacity() * size_of::<compact_str::CompactString>()
            + catalog.names.iter().filter(|n| n.is_heap_allocated()).map(|n| n.capacity()).sum::<usize>();
        // Descriptor/capture headers and captured locals remain necessary. This
        // is attribution, not a promise that all these bytes can be removed.
        let catalog_owned = deferred.iter().filter(|&&d| d).count() * size_of::<crate::function_catalog::Function>()
            + scopes * size_of::<crate::function_catalog::Scope>()
            + bindings * (size_of::<crate::function_catalog::Binding>() + size_of::<u32>())
            + catalog.functions.iter().enumerate().filter(|(i, _)| deferred[*i])
                .map(|(_, f)| f.captures.len() * size_of::<crate::function_catalog::Capture>()).sum::<usize>();
        let packed_creation_bytes: usize = bodies.values().filter_map(|b| match b {
            PreparedBody::Plan(plan) => Some(plan.capacity_bytes()), _ => None,
        }).sum();
        eprintln!("ferroscript-preparse-accounting: {}", serde_json::json!({
            "arena_used_bytes": self.arena, "arena_capacity_bytes": self.arena_capacity,
            "borrowed_source_bytes": self.source_bytes, "full_body_capacity_bytes": body_bytes,
            "full_bodies": full_bodies, "largest_deferred_body_allocations": largest, "deferred_body_arena_bytes": bytes,
            "semantic_capacity_bytes": self.semantic,
            "emission_semantic_capacity_bytes": scoping.capacity_bytes(),
            "semantic_arena_used_bytes": self.semantic_arena.0,
            "semantic_arena_capacity_bytes": self.semantic_arena.1,
            "semantic_flat_capacity_bytes": self.semantic - self.semantic_arena.1,
            "packed_scope_capacity_bytes": self.packed_scopes,
            "deferred_semantic_payload_bytes": semantic_payload, "total_semantic_payload_bytes": total_semantic_payload, "catalog_capacity_bytes": catalog_bytes,
            "functions": catalog.functions.len() - 1, "deferred_functions": deferred.iter().filter(|&&d| d).count(),
            "deferred_references": references, "total_references": self.references.iter().sum::<usize>(),
            "deferred_reference_bytes": references * size_of::<oxc_syntax::reference::Reference>(),
            "deferred_scopes": scopes, "total_scopes": catalog.scopes.len(),
            "deferred_bindings": bindings, "total_bindings": catalog.bindings.len(),
            "deferred_catalog_live_bytes": catalog_owned,
            "packed_creation_plan_bytes": packed_creation_bytes,
        }));
    }
}

// Diagnostic only. Vector capacities include their elements; count nested
// buffers separately without charging headers twice.
fn body_capacity(body: &super::Body) -> usize {
    fn vec<T>(v: &Vec<T>) -> usize { v.capacity() * size_of::<T>() }
    size_of::<super::Body>() + vec(&body.code) + vec(&body.context_ops)
        + vec(&body.private_fixups) + body.private_fixups.iter().map(|(_, s)| s.capacity()).sum::<usize>()
        + vec(&body.creations) + body.creations.iter().map(|c| vec(&c.environments)).sum::<usize>()
        + vec(&body.layouts) + body.layouts.iter().map(|l| vec(&l.bindings)).sum::<usize>()
        + vec(&body.layout_fixups) + vec(&body.patterns) + vec(&body.islands)
        + body.islands.iter().map(|s| vec(&s.3)).sum::<usize>()
        + body.names.retained_bytes()
        + vec(&body.fixups) + vec(&body.scope_keys) + vec(&body.binding_flags)
        + vec(&body.release) + vec(&body.strings)
        + body.strings.iter().map(vec).sum::<usize>() + vec(&body.string_fixups) + vec(&body.jumps)
        + vec(&body.class_sources) + vec(&body.regexps)
        + body.regexps.iter().map(|r| vec(&r.pattern) + vec(&r.flags)).sum::<usize>()
        + vec(&body.templates) + body.templates.iter().map(|t| vec(&t.quasis)
            + t.quasis.iter().map(|(raw, cooked)| vec(raw) + cooked.as_ref().map_or(0, vec)).sum::<usize>()).sum::<usize>()
}
