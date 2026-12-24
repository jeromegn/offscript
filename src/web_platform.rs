//! Whole-program web API roots. Shared runtimes retain their configured surface.
//! A row owns public names, dependencies, its option switch and optional prelude.
use crate::JavascriptOptions;
use tarnik_ast::{WatInstruction as W, WatModule};

pub(crate) type Mask = u64;
// A compile-time sorted, immutable lookup table: no hash state, allocation or
// interning on the per-program scan. Only ASCII API names are registered.
const fn sort_names<const N: usize>(
    mut names: [(&'static str, Mask); N],
) -> [(&'static str, Mask); N] {
    let mut i = 1;
    while i < N {
        let mut j = i;
        while j > 0 && name_less(names[j].0, names[j - 1].0) {
            let v = names[j];
            names[j] = names[j - 1];
            names[j - 1] = v;
            j -= 1;
        }
        i += 1;
    }
    names
}
const fn name_less(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let mut i = 0;
    while i < a.len() && i < b.len() {
        if a[i] != b[i] {
            return a[i] < b[i];
        }
        i += 1;
    }
    a.len() < b.len()
}
macro_rules! groups {
    ($($id:ident { names: [$($name:literal $(=> [$($entry_dep:ident),*])?),*], deps: [$($dep:ident),*], option: [$($field:ident = $off:expr)?], enabled: $enabled:expr, prelude: $prelude:expr $(, kernel: $kernel:literal)? $(, sources: [$($source:expr),*])? $(, native: [$($prefix:literal),*])? $(, private: [$($private:ident),*])? $(, host: [$($host:literal),*])? }),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Group { $($id),* }
        pub(crate) const GROUPS: &[Row] = &[$(Row { id: Group::$id, names: &[$($name),*], deps: 0 $(| bit(Group::$dep))*, enabled: $enabled, prelude: $prelude, kernels: &[$($kernel)?], sources: &[$($($source),*)?], native: &[$($($prefix),*)?], private: 0 $($(| bit(Group::$private))*)?, host: &[$($($host),*)?] }),*];
        const NAMES: [(&str,Mask); 0 $($(+ {let _=$name;1usize})*)*] =
            sort_names([$($(($name,bit(Group::$id) $($(| bit(Group::$entry_dep))*)?),)*)*]);
        pub(crate) fn name_mask(name: &str) -> Mask {
            NAMES.binary_search_by(|(candidate,_)|candidate.cmp(&name)).map_or(0,|i|NAMES[i].1)
        }
        fn restrict(mut options: JavascriptOptions, mask: Mask) -> JavascriptOptions {
            $(if mask & bit(Group::$id) == 0 { $(options.$field = $off;)? })*
            options
        }
    }
}
pub(crate) struct Row {
    pub id: Group,
    pub names: &'static [&'static str],
    deps: Mask,
    enabled: fn(JavascriptOptions) -> bool,
    prelude: Option<fn(JavascriptOptions, Mask) -> &'static str>,
    kernels: &'static [&'static str],
    sources: &'static [&'static str],
    native: &'static [&'static str],
    private: Mask,
    /// Host-contract requirements; implementation imports remain lazy.
    #[allow(dead_code)]
    pub host: &'static [&'static str],
}
pub(crate) const fn bit(group: Group) -> Mask {
    1 << group as u8
}
groups! {
    Codecs { names: ["TextEncoder", "TextDecoder"], deps: [], option: [text_codecs = false], enabled: |o| o.text_codecs, prelude: None, native: ["fs_codec_"] },
    Exceptions { names: ["DOMException"], deps: [], option: [web_exceptions = false], enabled: |o| o.web_exceptions, prelude: None, native: ["fs_web_exc_"] },
    Base64 { names: ["atob", "btoa"], deps: [], option: [web_base64 = false], enabled: |o| o.web_base64, prelude: None, native: ["fs_web_b64_"], private: [Exceptions] },
    Events { names: ["Event", "EventTarget", "CustomEvent"], deps: [], option: [web_events = Some(false)], enabled: |o| o.web_events.unwrap_or(true), prelude: None, native: ["fs_web_evt_"], private: [Exceptions] },
    Abort { names: ["AbortController", "AbortSignal"], deps: [], option: [web_abort = Some(false)], enabled: |o| o.web_abort.unwrap_or(true), prelude: None, native: ["fs_web_abort_"], private: [Events] },
    Clone { names: ["structuredClone"], deps: [], option: [web_clone = false], enabled: |o| o.web_clone, prelude: None, native: ["fs_web_clone_"], private: [Exceptions] },
    Url { names: ["URL", "URLSearchParams"], deps: [], option: [web_url = false], enabled: |o| o.web_url, prelude: None, native: ["fs_web_url_"] },
    Pattern { names: ["URLPattern"], deps: [], option: [web_url_pattern = false], enabled: |o| o.web_url_pattern, prelude: None, native: ["fs_web_pat_"], private: [Url] },
    Streams { names: ["ReadableStream", "ReadableStreamDefaultReader", "ReadableStreamBYOBReader", "ReadableStreamDefaultController", "ReadableByteStreamController", "ReadableStreamBYOBRequest", "WritableStream", "WritableStreamDefaultWriter", "WritableStreamDefaultController", "TransformStream", "TransformStreamDefaultController", "ByteLengthQueuingStrategy", "CountQueuingStrategy"], deps: [], option: [web_streams = false], enabled: |o| o.web_streams, prelude: Some(|_, mask| crate::web_streams::source(mask & bit(Group::TextStreams) != 0)), kernel: "fs_web_streams_", sources: [crate::web_streams::SOURCE, crate::web_streams::CODEC_SOURCE], private: [Abort] },
    TextStreams { names: ["TextEncoderStream", "TextDecoderStream"], deps: [Streams, Codecs], option: [], enabled: |o| o.web_streams && o.text_codecs, prelude: None, kernel: "fs_web_streams_codec_" },
    Console { names: ["console", "print"], deps: [], option: [], enabled: |_| true, prelude: None },
    GlobalEvents { names: ["self", "addEventListener", "removeEventListener", "dispatchEvent", "onerror", "onunhandledrejection", "onrejectionhandled", "ErrorEvent", "PromiseRejectionEvent", "reportError"], deps: [], option: [web_global_events = Some(false)], enabled: |o| o.web_global_events.unwrap_or(true), prelude: None, native: ["fs_web_global_", "fs_web_error_"], private: [Events, Task] },
    Timers { names: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"], deps: [], option: [web_timers = Some(false)], enabled: |o| o.web_timers.unwrap_or(true), prelude: None, native: ["fs_web_timer_"] },
    Performance { names: ["performance", "Performance"], deps: [], option: [web_performance = Some(false)], enabled: |o| o.web_performance.unwrap_or(true), prelude: None, native: ["fs_web_perf_"], private: [Events] },
    Navigator { names: ["navigator"], deps: [], option: [web_navigator = Some(false)], enabled: |o| o.web_navigator.unwrap_or(true), prelude: None, native: ["fs_web_nav_"] },
    Messaging { names: ["MessageChannel", "MessagePort", "MessageEvent"], deps: [], option: [web_messaging = Some(false)], enabled: |o| o.web_messaging.unwrap_or(true), prelude: None, native: ["fs_web_msg_"], private: [Events, Task, Clone] },
    Headers { names: ["Headers"], deps: [], option: [web_headers = Some(false)], enabled: |o| crate::web_fetch::headers(o, None), prelude: None, native: ["fs_web_hdr_"] },
    Blob { names: ["Blob", "File", "createObjectURL", "revokeObjectURL"], deps: [Codecs, Streams, Url], option: [web_blob = Some(false)], enabled: |o| crate::web_fetch::blob(o, None), prelude: None, native: ["fs_web_blob_"] },
    FormData { names: ["FormData"], deps: [Blob], option: [web_form_data = Some(false)], enabled: |o| crate::web_fetch::form_data(o, None), prelude: None, native: ["fs_web_form_"] },
    Compression { names: ["CompressionStream", "DecompressionStream"], deps: [Streams], option: [web_compression = Some(false)], enabled: |o| crate::web_compression::enabled(o,None), prelude: Some(|_,_|crate::web_compression::SOURCE), kernel: "fs_web_compression_", sources: [crate::web_compression::SOURCE] },
    Fetch { names: ["Request", "Response", "fetch"], deps: [Headers, FormData, Clone, Abort], option: [web_fetch = Some(false)], enabled: |o| crate::web_fetch::fetch(o, None), prelude: Some(|o, _| crate::web_fetch::source(o)), kernel: "fs_web_fetch_", sources: [crate::web_fetch::SOURCE, crate::web_fetch::HOST_SOURCE] },
    Task { names: [], deps: [], option: [], enabled: |_| true, prelude: None, native: ["fs_web_task_"] },
    Crypto { names: ["crypto" => [CryptoAlgorithms], "Crypto", "CryptoKey" => [CryptoAlgorithms], "SubtleCrypto" => [CryptoAlgorithms]], deps: [], option: [web_crypto = false], enabled: |o| crate::web_crypto::enabled(o,None), prelude: None, kernel: "fs_web_crypto_", private: [Exceptions, Codecs], host: ["offscript.crypto.host"] },
    CryptoAlgorithms { names: [], deps: [Crypto], option: [], enabled: |o| crate::web_crypto::enabled(o,None), prelude: Some(|_,_|crate::web_crypto::SOURCE), kernel: "fs_web_crypto_algorithm_", sources: [crate::web_crypto::SOURCE], private: [Clone, Exceptions, Codecs] },
    Wasm { names: ["WebAssembly"], deps: [Fetch], option: [web_assembly = Some(false)], enabled: |o| crate::web_assembly::enabled(o,None), prelude: Some(|_,_|crate::web_assembly::SOURCE), kernel: "fs_web_asm_", sources: [crate::web_assembly::SOURCE], native: ["fs_web_wasm_"], host: ["offscript:engines.load", "offscript:wasm.bootstrap"] },
    Interop { names: ["JAWSM", "__es"], deps: [Codecs, Exceptions, Base64, Events, Abort, Clone, Url, Pattern, Streams, TextStreams, Console, GlobalEvents, Timers, Performance, Navigator, Messaging, Headers, Blob, FormData, Compression, Fetch, Crypto, CryptoAlgorithms, Wasm], option: [], enabled: |_| true, prelude: None },
    // Opt-in Node.js layer (src/node_compat.rs). Last, so earlier rows keep their bits.
    NodeCompat { names: ["Buffer", "process", "setImmediate", "clearImmediate", "global", "WebSocket"], deps: [Codecs, Exceptions, Base64, Events, Abort, Clone, Url, Streams, TextStreams, Console, Timers, Performance, Messaging, Blob, Fetch, Crypto, CryptoAlgorithms, Compression], option: [node_compat = false], enabled: |o| o.node_compat, prelude: Some(|_, _| crate::node_compat::PRELUDE_SOURCE), kernel: "fs_node_", sources: [crate::node_compat::PRELUDE_SOURCE], host: ["offscript:node.text", "offscript:node.take", "offscript:node.hrtime", "offscript:node.write_std", "offscript:node.zlib_oneshot", "offscript:node.zlib_create", "offscript:node.zlib_push", "offscript:node.zlib_close", "offscript:node.zlib_crc32", "offscript:node.zlib_bind", "offscript:node.crypto_bind", "offscript:node.crypto_call", "offscript:node.io_bind", "offscript:node.tcp_start", "offscript:node.tcp_ctl", "offscript:node.fs_call"] },
}
const _: () = assert!(GROUPS.len() < 64);
pub(crate) const ALL: Mask = (1 << GROUPS.len()) - 1;

/// Names are a deliberate closed-program policy, independent of capability
/// escape analysis. Ordinary reflection and computed expressions add no roots.
pub(crate) fn names(program: &oxc_ast::ast::Program<'_>) -> Mask {
    scan_names(program, true)
}

/// Eligibility hints for guarded native calls; dynamic code alone must not
/// add speculative branches to unrelated callers. This does not select roots.
pub(crate) fn call_hint_names(program: &oxc_ast::ast::Program<'_>) -> Mask {
    scan_names(program, false)
}
fn scan_names(program: &oxc_ast::ast::Program<'_>, dynamic: bool) -> Mask {
    use oxc_ast::ast::*;
    use oxc_ast_visit::{Visit, walk};
    struct Scan {
        mask: Mask,
        dynamic: bool,
    }
    impl Scan {
        fn name(&mut self, name: &str) {
            self.mask |= name_mask(name);
        }
    }
    impl<'a> Visit<'a> for Scan {
        fn visit_identifier_reference(&mut self, i: &IdentifierReference<'a>) {
            self.name(i.name.as_str());
            if self.dynamic && matches!(i.name.as_str(), "eval" | "Function") {
                self.mask = ALL;
            }
        }
        fn visit_identifier_name(&mut self, i: &IdentifierName<'a>) {
            self.name(i.name.as_str());
        }
        fn visit_string_literal(&mut self, s: &StringLiteral<'a>) {
            if let Some(s) = s.value.as_str() {
                self.name(s);
            }
        }
        fn visit_template_literal(&mut self, t: &TemplateLiteral<'a>) {
            if t.expressions.is_empty() {
                if let Some(s) = t
                    .quasis
                    .first()
                    .and_then(|q| q.value.cooked.as_ref())
                    .and_then(|s| s.as_str())
                {
                    self.name(s);
                }
            }
            walk::walk_template_literal(self, t);
        }
        fn visit_import_expression(&mut self, i: &ImportExpression<'a>) {
            if self.dynamic && !matches!(i.source.without_parentheses(), Expression::StringLiteral(_)) {
                self.mask = ALL;
            }
            walk::walk_import_expression(self, i);
        }
        fn visit_call_expression(&mut self, c: &CallExpression<'a>) {
            if self.dynamic && matches!(c.callee.without_parentheses(),Expression::StaticMemberExpression(m) if matches!(m.property.name.as_str(),"eval"|"Function"|"constructor"))
            {
                self.mask = ALL;
            }
            walk::walk_call_expression(self, c);
        }
    }
    let mut scan = Scan { mask: 0, dynamic };
    scan.visit_program(program);
    scan.mask
}

pub(crate) fn features(
    program: &oxc_ast::ast::Program<'_>,
    scoping: &oxc_semantic::Scoping,
    found: [bool; 4],
    policy: crate::WebLinking,
) -> ([bool; 4], Mask) {
    match policy {
        crate::WebLinking::Conservative => {
            crate::feature_use::whole_features(program, scoping, found)
        }
        crate::WebLinking::Names => (
            crate::feature_use::oxc_features(program, scoping, found),
            names(program),
        ),
        crate::WebLinking::All => (
            crate::feature_use::oxc_features(program, scoping, found),
            ALL,
        ),
    }
}

/// HTTP retains its own request and response implementation. Only link
/// optional host capabilities and stream constructors the app can reach.
pub(crate) fn select_http(options: &mut JavascriptOptions, mask: Mask, body_api: impl FnOnce() -> bool) {
    options.web_crypto &= mask & bit(Group::Crypto) != 0;
    options.web_streams &= mask & (
        bit(Group::Streams) | bit(Group::TextStreams) | bit(Group::Blob) | bit(Group::FormData)
    ) != 0 || body_api();
}

pub(crate) fn select(options: JavascriptOptions, mut mask: Mask) -> (JavascriptOptions, Mask) {
    // Dependency closure is bounded by the immutable row count, with no maps or
    // retained AST. Eligibility is evaluated against the original configuration.
    let available = GROUPS
        .iter()
        .filter(|r| (r.enabled)(options))
        .fold(0, |m, r| m | bit(r.id));
    mask &= available;
    loop {
        let next = GROUPS
            .iter()
            .filter(|r| mask & bit(r.id) != 0)
            .fold(mask, |m, r| m | r.deps)
            & available;
        if next == mask {
            break;
        }
        mask = next;
    }
    (restrict(options, mask), mask)
}
pub(crate) fn preludes(
    options: JavascriptOptions,
    mask: Mask,
) -> impl Iterator<Item = &'static str> {
    GROUPS
        .iter()
        .filter(move |r| mask & bit(r.id) != 0)
        .filter_map(move |r| r.prelude.map(|source| source(options, mask)))
}

pub(crate) fn console_primitive_only(module: &mut WatModule) {
    // Only selected when no reachable console method/formatter exists. Primitive
    // print retains its output path; the inspection graph becomes unreachable.
    for name in ["Console_dir", "Console_extra", "Console_table"] {
        if let Some(f) = module.get_function_mut(name) {
            f.set_body(vec![W::ref_null_any()]);
        }
    }
    if let Some(f) = module.get_function_mut("fs_console_format") {
        f.set_body(vec![W::local_get("$arguments_value")]);
    }
    if let Some(f) = module.get_function_mut("fs_console_inspect") {
        f.set_body(vec![W::local_get("$value"), W::call("$fs_ci_string")]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references_and_dynamic_capabilities_select_rows() {
        let mask = |source: &str| {
            let arena = oxc_allocator::Allocator::default();
            crate::oxc_native::Script::prepare_whole_policy(
                &arena,
                source,
                [false; 4],
                crate::WebLinking::Conservative,
            )
            .unwrap()
            .unwrap()
            .web_features
        };
        assert_eq!(mask("print(1);"), 0);
        for (source, group) in [
            ("typeof URL;", Group::Url),
            ("new ReadableStream();", Group::Streams),
            ("typeof fetch;", Group::Fetch),
            ("structuredClone({x:1});", Group::Clone),
        ] {
            assert_eq!(mask(source), bit(group), "{source}");
        }
        for source in [
            "typeof eval;",
            "class C { m(){return this} } var f=(new C).m; var root=f(); root['U'+'RL'];",
            "var o={get f(){return this}};",
            "Object.defineProperty({},'x',{value:1});",
            "var c=(function(){})?.['con'+'structor']; c('return this')();",
            "var f; [f]=[({})['con'+'structor']]; f();",
            "var U=URL; typeof U['create'+'ObjectURL'];",
            "var U=globalThis.URL; typeof U['create'+'ObjectURL'];",
            "globalThis['Readable'+'Stream'];",
            "var root=globalThis; root['fet'+'ch'];",
            "function f(){return this;} var root=f(); root['U'+'RL'];",
            "function f(){return this.hidden;} f();",
            "'URL' in globalThis;",
            "Object.getOwnPropertyNames(globalThis);",
        ] {
            assert_eq!(mask(source), ALL, "{source}");
        }
    }

    #[test]
    fn names_are_sorted_and_do_not_run_capability_analysis() {
        assert!(NAMES.windows(2).all(|w| w[0].0 < w[1].0));
        let scan = |source: &str| {
            let arena = oxc_allocator::Allocator::default();
            crate::oxc_native::Script::prepare_whole_policy(
                &arena,
                source,
                [false; 4],
                crate::WebLinking::Names,
            )
            .unwrap()
            .unwrap()
            .web_features
        };
        assert_eq!(scan("this; var root=globalThis; root['U'+'RL'];"), 0);
        for source in [
            "typeof URL;",
            "this.URL;",
            "var {URL:U}=globalThis;",
            "var o={URL:1};",
            "['URL'];",
            "`URL`;",
        ] {
            assert_eq!(scan(source), bit(Group::Url), "{source}");
        }
        assert_eq!(
            select(JavascriptOptions::default(), scan("crypto; WebAssembly;")).1,
            select(JavascriptOptions::default(),bit(Group::Wasm)).1
                | (if cfg!(feature = "web-crypto") { bit(Group::Crypto) | bit(Group::CryptoAlgorithms) } else { 0 })
        );
        let baseline = crate::units::option_bits(JavascriptOptions::default());
        for policy in [
            crate::WebLinking::Names,
            crate::WebLinking::Conservative,
            crate::WebLinking::All,
        ] {
            assert_eq!(
                baseline,
                crate::units::option_bits(JavascriptOptions {
                    web_linking: policy,
                    ..Default::default()
                })
            );
        }
    }

    #[test]
    fn standalone_policies_honor_explicit_group_opt_outs() {
        for policy in [
            crate::WebLinking::Names,
            crate::WebLinking::Conservative,
            crate::WebLinking::All,
        ] {
            let options = JavascriptOptions {
                web_linking: policy,
                web_url: false,
                web_streams: false,
                ..Default::default()
            };
            let artifact = crate::compile_javascript_with_options(
                "console.log(typeof URL, typeof ReadableStream);",
                options,
            )
            .unwrap();
            let module =
                wasmtime::Module::new(crate::units::testing::engine(), &artifact.wasm).unwrap();
            assert_eq!(
                crate::execute_javascript_module(&module).unwrap(),
                "undefined undefined\n"
            );
        }
    }

    #[test]
    fn individually_selected_groups_keep_their_private_native_dependencies() {
        let options = JavascriptOptions::default();
        for row in GROUPS
            .iter()
            .filter(|r| (r.enabled)(options) && !r.names.is_empty())
        {
            let source = format!("print(typeof {});", row.names[0]);
            let artifact = crate::compile_javascript_with_options(&source, options).unwrap();
            let module = wasmtime::Module::new(crate::units::testing::engine(), &artifact.wasm)
                .unwrap_or_else(|e| panic!("{:?}: {e}", row.id));
            let output = crate::execute_javascript_module(&module).unwrap();
            assert_ne!(output, "undefined\n", "{:?}", row.id);
        }
    }

    #[test]
    fn standalone_target_does_not_root_unused_web_groups() {
        use crate::target::{self, Scripts};
        let artifact = target::on_compiler_thread("web-size-target", |compiler| {
            let [a, b, c, d] = target::RUNTIME_PRELUDES;
            let sources = [a, b, c, d, "print(1);", target::DRAIN_JOBS];
            let mut translation = compiler.translate(Scripts::new(&sources))?;
            translation.install_runtime()?;
            translation.install_host_boundary("web_size_console")?;
            let module = translation.module();
            target::add_wat_function(
                module,
                "web_size_run",
                &[],
                None,
                &[],
                "call $install_globals call $init",
            );
            module.add_export("run", "func", "$web_size_run");
            translation.finish()
        })
        .unwrap();
        assert!(
            artifact.wasm.len() <= 1_076_548 * 102 / 100,
            "target: {} bytes",
            artifact.wasm.len()
        );
    }

    #[test]
    fn crypto_and_webassembly_selection_are_independent() {
        let options = JavascriptOptions::default();
        let (_, mask) = select(JavascriptOptions { web_assembly: Some(false), ..options }, name_mask("crypto") | name_mask("WebAssembly"));
        assert_eq!(mask & bit(Group::Wasm), 0);
        assert_eq!(mask & bit(Group::Crypto) != 0, cfg!(feature = "web-crypto"));
        let (_, mask) = select(JavascriptOptions { web_crypto: false, ..options }, name_mask("crypto") | name_mask("WebAssembly"));
        assert_ne!(mask & bit(Group::Wasm), 0);
        assert_eq!(mask & (bit(Group::Crypto) | bit(Group::CryptoAlgorithms)), 0);
    }

    #[test]
    fn rows_have_unique_names_and_close_dependencies_without_enabling_disabled_options() {
        let mut names = std::collections::HashSet::new();
        for row in GROUPS {
            for name in row.names {
                assert!(names.insert(name));
                assert_ne!(name_mask(name) & bit(row.id), 0);
            }
        }
        let options = JavascriptOptions::default();
        let (empty, mask) = select(options, 0);
        assert_eq!(mask, 0);
        assert!(!empty.web_url && !empty.web_clone && !empty.web_streams);
        let (_, mask) = select(options, bit(Group::Fetch));
        for g in [
            Group::Fetch,
            Group::Headers,
            Group::Blob,
            Group::FormData,
            Group::Streams,
            Group::Url,
            Group::Codecs,
            Group::Clone,
            Group::Abort,
        ] {
            assert_ne!(mask & bit(g), 0, "{g:?}");
        }
        assert_eq!(mask & bit(Group::TextStreams), 0);
        if crate::web_crypto::enabled(options, None) {
            let (restricted, crypto) = select(JavascriptOptions {
                text_codecs: false, web_clone: false, web_exceptions: false, ..options
            }, name_mask("crypto"));
            assert_eq!(crypto, bit(Group::Crypto) | bit(Group::CryptoAlgorithms));
            assert!(!restricted.web_clone && !restricted.web_exceptions && !restricted.text_codecs);
            for g in [Group::Clone, Group::Exceptions, Group::Codecs] {
                assert_ne!(native_mask(crypto) & bit(g), 0, "private {g:?}");
            }
        }
        let options = JavascriptOptions {
            text_codecs: false,
            ..options
        };
        let (_, mask) = select(options, bit(Group::TextStreams));
        assert_eq!(mask, 0);
    }
}

// Native implementation dependencies do not change public eligibility/options.
// The closure is bounded by the registry size and lives for one generation.
fn native_mask(mut mask: Mask) -> Mask {
    loop {
        let next = GROUPS
            .iter()
            .filter(|r| mask & bit(r.id) != 0)
            .fold(mask, |m, r| m | r.private);
        if next == mask {
            return mask;
        }
        mask = next;
    }
}
// The generator is synchronous on its compiler thread. RAII restores this
// temporary mask even on an unwind; shared-runtime generation never sets it.
thread_local! {static NATIVE_MASK:std::cell::Cell<Mask>=const {std::cell::Cell::new(ALL)};}
fn keep_native_body(name: &str) -> bool {
    if !name.starts_with("fs_") || crate::text_codec::buffer_transfer(name) {
        return true;
    }
    NATIVE_MASK.with(|mask| {
        let mut longest = 0;
        let mut keep = true;
        for row in GROUPS {
            for prefix in row.native.iter().chain(row.kernels.iter()) {
                if prefix.len() > longest && name.starts_with(*prefix) {
                    longest = prefix.len();
                    keep = mask.get() & bit(row.id) != 0;
                }
            }
        }
        keep
    })
}
pub(crate) fn generate_runtime(mask: Mask) -> WatModule {
    struct Reset(Mask);
    impl Drop for Reset {
        fn drop(&mut self) {
            NATIVE_MASK.with(|m| m.set(self.0));
        }
    }
    let _reset = Reset(NATIVE_MASK.with(|m| m.replace(native_mask(mask))));
    tarnik_ast::with_body_filter(keep_native_body, jawsm::wasm::generate_module)
}

/// Strip optional bridge kernels before __es registers aliases to them. Kernel
/// namespaces contain only that row's native functions, globals and imports.
pub(crate) fn prune_kernels(module: &mut WatModule, mask: Mask) {
    for row in GROUPS.iter().filter(|row| mask & bit(row.id) == 0) {
        for &prefix in row.kernels {
            module.retain_functions(|f| !f.name.starts_with(prefix));
            module
                .globals
                .retain(|name, _| !name.trim_start_matches('$').starts_with(prefix));
            module.imports.retain(|(_,_,ty)|!matches!(ty,tarnik_ast::WasmType::Func{name:Some(name),..} if name.trim_start_matches('$').starts_with(prefix)));
        }
    }
}

pub(crate) fn trusted_sources() -> impl Iterator<Item = &'static &'static str> {
    GROUPS.iter().flat_map(|row| row.sources.iter())
}
pub(crate) fn is_runtime_source(source: &str) -> bool {
    trusted_sources().any(|runtime| {
        runtime.len() == source.len() && (runtime.as_ptr() == source.as_ptr() || *runtime == source)
    })
}
