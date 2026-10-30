//! GC-stable key hashing and hidden collection backing; no host calls.
use anyhow::{Context, Result};
use jawsm::WasmTranslator;
use tarnik_ast::{
    Global, Nullable, StructField, WasmType as T, WatFunction, WatInstruction as W, WatModule,
};

fn raw(
    m: &mut WatModule,
    name: &str,
    params: &[(&str, T)],
    result: T,
    locals: &[(&str, T)],
    body: &str,
) {
    let mut f = WatFunction::new(name);
    for (name, ty) in params {
        f.add_param(*name, ty);
    }
    f.add_result(result);
    for (name, ty) in locals {
        f.add_local_exact(*name, ty.clone());
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    m.add_function(f);
}
fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

pub fn install(translator: &mut WasmTranslator) -> Result<()> {
    let m = &mut translator.module;
    m.add_type(
        "$CollectionBacking",
        T::Struct(vec![StructField {
            name: Some("$data".into()),
            ty: T::Anyref,
            mutable: false,
        }]),
    );
    m.globals.insert(
        "$fs_collection_identity".into(),
        Global {
            name: "$fs_collection_identity".into(),
            ty: T::I32,
            mutable: true,
            init: vec![W::i32_const(0)],
        },
    );
    // PropertyMap.identity shares its high bit with non-extensibility; object
    // hashes use the low 31 bits and preserve that state when first assigned.
    raw(
        m,
        "fs_collection_hash",
        &[("$key", T::Anyref)],
        T::I32,
        &[
            ("$hash", T::I32),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$code", T::I32),
            ("$offset", T::I32),
            ("$static", T::I32),
            ("$digits", T::Ref("$I32Array".into(), Nullable::True)),
            ("$map", T::r#ref("$PropertyMap")),
            ("$bits", T::I64),
            ("$number", T::F64),
        ],
        r#"
      local.get $key ref.is_null if i32.const 7 return end
      local.get $key ref.test (ref i31) if local.get $key ref.cast (ref i31) i31.get_s i32.const 11 i32.add return end
      local.get $key ref.test (ref $Number) if
        local.get $key ref.cast (ref $Number) struct.get $Number $value local.tee $number
        f64.const 0 f64.eq if i32.const 0 return end
        local.get $number local.get $number f64.ne if i32.const 2143289344 return end
        local.get $number i64.reinterpret_f64 local.tee $bits i32.wrap_i64
        local.get $bits i64.const 32 i64.shr_u i32.wrap_i64 i32.xor local.set $hash
      else
        local.get $key ref.test (ref $String) local.get $key ref.test (ref $StaticString) i32.or if
          local.get $key ref.test (ref $String) if
            local.get $key ref.cast (ref $String) call $fs_string_hash local.set $hash
          else
            local.get $key ref.cast (ref $StaticString) struct.get $StaticString $offset local.set $offset
            local.get $key ref.cast (ref $StaticString) struct.get $StaticString $length local.set $n
            i32.const -2128831035 local.set $hash
            block $end loop $chars
              local.get $i local.get $n i32.ge_u br_if $end
              local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u
              local.get $hash i32.xor i32.const 16777619 i32.mul local.set $hash
              local.get $i i32.const 1 i32.add local.set $i br $chars
            end end
          end
        else
          local.get $key ref.test (ref $BigInt) if
            local.get $key ref.cast (ref $BigInt) struct.get $BigInt $digits local.tee $digits array.len local.set $n
            local.get $key ref.cast (ref $BigInt) struct.get $BigInt $negative local.set $hash
            block $big_end loop $big
              local.get $i local.get $n i32.ge_u br_if $big_end
              local.get $hash local.get $digits local.get $i array.get $I32Array i32.xor i32.const 16777619 i32.mul local.set $hash
              local.get $i i32.const 1 i32.add local.set $i br $big
            end end
          else
            local.get $key ref.test (ref $Symbol) if
              local.get $key ref.cast (ref $Symbol) struct.get $Symbol $identity local.set $hash
              local.get $hash i32.eqz if
                global.get $fs_collection_identity i32.const 1 i32.add local.tee $hash i32.eqz if i32.const 1 local.set $hash end
                local.get $hash global.set $fs_collection_identity
                local.get $key ref.cast (ref $Symbol) local.get $hash struct.set $Symbol $identity
              end
            else
              local.get $key call $fs_ensure_propertymap ref.as_non_null local.tee $map
              struct.get $PropertyMap $identity i32.const 2147483647 i32.and local.set $hash
              local.get $hash i32.eqz if
                global.get $fs_collection_identity i32.const 1 i32.add i32.const 2147483647 i32.and
                local.tee $hash i32.eqz if i32.const 1 local.set $hash end
                local.get $hash global.set $fs_collection_identity
                local.get $map local.get $map struct.get $PropertyMap $identity
                i32.const -2147483648 i32.and local.get $hash i32.or struct.set $PropertyMap $identity
              end
            end
          end
        end
      end
      local.get $hash local.get $hash i32.const 16 i32.shr_u i32.xor i32.const -2048144789 i32.mul local.set $hash
      local.get $hash local.get $hash i32.const 13 i32.shr_u i32.xor
    "#,
    );
    raw(
        m,
        "fs_collection_equal",
        &[("$a", T::Anyref), ("$b", T::Anyref)],
        T::I32,
        &[
            ("$i", T::I32),
            ("$x", T::r#ref("$I32Array")),
            ("$y", T::r#ref("$I32Array")),
            ("$na", T::F64),
            ("$nb", T::F64),
        ],
        r#"
      local.get $a ref.cast (ref null eq) local.get $b ref.cast (ref null eq) ref.eq if i32.const 1 return end
      local.get $a ref.test (ref $Number) local.get $b ref.test (ref $Number) i32.and if
        local.get $a ref.cast (ref $Number) struct.get $Number $value local.set $na
        local.get $b ref.cast (ref $Number) struct.get $Number $value local.set $nb
        local.get $na local.get $nb f64.eq
        local.get $na local.get $na f64.ne local.get $nb local.get $nb f64.ne i32.and i32.or return
      end
      local.get $a ref.test (ref $BigInt) local.get $b ref.test (ref $BigInt) i32.and if
        local.get $a ref.cast (ref $BigInt) struct.get $BigInt $negative
        local.get $b ref.cast (ref $BigInt) struct.get $BigInt $negative i32.ne if i32.const 0 return end
        local.get $a ref.cast (ref $BigInt) struct.get $BigInt $digits local.tee $x array.len
        local.get $b ref.cast (ref $BigInt) struct.get $BigInt $digits local.tee $y array.len i32.ne if i32.const 0 return end
        block $end loop $digits
          local.get $i local.get $x array.len i32.ge_u br_if $end
          local.get $x local.get $i array.get $I32Array local.get $y local.get $i array.get $I32Array i32.ne if i32.const 0 return end
          local.get $i i32.const 1 i32.add local.set $i br $digits
        end end
        i32.const 1 return
      end
      local.get $a local.get $b call $strict_equal i31.get_s
    "#,
    );
    raw(
        m,
        "fs_collection_bind",
        &[("$object", T::Anyref), ("$data", T::Anyref)],
        T::Anyref,
        &[],
        r#"
      local.get $object ref.cast (ref $Object) local.get $data struct.new $CollectionBacking struct.set $Object $value
      local.get $data
    "#,
    );
    raw(
        m,
        "fs_collection_state",
        &[("$object", T::Anyref)],
        T::Anyref,
        &[("$value", T::Anyref)],
        r#"
      local.get $object ref.test (ref $Object) if
        local.get $object ref.cast (ref $Object) struct.get $Object $value local.tee $value ref.test (ref $CollectionBacking) if
          local.get $value ref.cast (ref $CollectionBacking) struct.get $CollectionBacking $data return
        end
      end
      ref.null any
    "#,
    );
    let mut setup = WatFunction::new("fs_collection_install");
    let namespace = m.add_data(utf16("JAWSM")).0;
    for (name, helper, count, boxing) in [
        ("collectionHash", "fs_collection_hash", 1, 0),
        ("collectionEqual", "fs_collection_equal", 2, 1),
        ("collectionBind", "fs_collection_bind", 2, 2),
        ("collectionState", "fs_collection_state", 1, 2),
    ] {
        let wrapper = format!("{helper}_js");
        let mut f = WatFunction::new(&wrapper);
        for (name, ty) in [
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(name, &ty);
        }
        f.add_result(T::Anyref);
        for i in 0..count {
            f.add_instructions(vec![
                W::local_get("$arguments"),
                W::i32_const(i),
                W::call("$get_arguments_element"),
            ]);
        }
        f.add_instruction(W::call(format!("${helper}")));
        if boxing == 0 {
            f.add_instruction(W::Identifier("f64.convert_i32_u\ncall $new_number".into()));
        }
        if boxing == 1 {
            f.add_instruction(W::Identifier("ref.i31".into()));
        }
        m.add_function(f);
        let property = m.add_data(utf16(name)).0;
        setup.add_instructions(vec![
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::i32_const(namespace as i32),
            W::call("$get_variable"),
            W::i32_const(property as i32),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func(format!("${wrapper}")),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    m.add_function(setup);
    translator
        .function_stack
        .last_mut()
        .context("missing script")?
        .prepend_instructions(vec![W::call("$fs_collection_install")]);
    Ok(())
}

/// Live-heap measurements for docs/weak-references.md. Run with
/// `scripts/agent-cargo.sh test --lib weak_layout_report -- --ignored --nocapture`.
#[cfg(test)]
mod weak_layout_report {
    use wasmtime::Module;

    /// Live GC heap bytes after running `source` to completion and collecting.
    fn live_bytes(source: &str) -> usize {
        let artifact = crate::compile_javascript(source).unwrap();
        let engine = crate::host::engine(false).unwrap();
        let module = Module::new(&engine, &artifact.wasm).unwrap();
        let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
        store.gc(None).unwrap();
        store.gc_heap_allocated_bytes()
    }

    #[test]
    #[ignore]
    fn weak_layout_report() {
        const N: usize = 20_000;
        let kinds: &[(&str, &str)] = &[
            ("{}", "{}"),
            ("{a,b,c}", "{a:i,b:i,c:i}"),
            ("[]", "[]"),
            ("[i,i,i]", "[i,i,i]"),
            ("function(){} (no capture)", "function(){}"),
            ("closure over i", "(function(j){ return function(){ return j; }; })(i)"),
            ("new Promise", "new Promise(function(){})"),
            ("Symbol()", "Symbol()"),
        ];
        let program = |factory: &str, store: &str| {
            format!(
                "var keep = new Array({N}); var wm = new WeakMap(); \
                 for (var i = 0; i < {N}; i++) {{ var k = {factory}; keep[i] = k; {store} }}"
            )
        };
        let baseline = live_bytes(&program("null", ""));
        println!("{:<28} {:>14} {:>16}", "kind", "bytes/object", "bytes/weak entry");
        for (name, factory) in kinds {
            let plain = live_bytes(&program(factory, ""));
            let keyed = live_bytes(&program(factory, "wm.set(k, true);"));
            println!(
                "{:<28} {:>14.1} {:>16.1}",
                name,
                (plain as f64 - baseline as f64) / N as f64,
                (keyed as f64 - plain as f64) / N as f64
            );
        }
        // Per-collection and per-registration costs.
        let collections = |body: &str| format!(
            "var keys = [], held = []; for (var i = 0; i < {N}; i++) {{ var k = {{}}; keys.push(k); {body} }}"
        );
        let plain = live_bytes(&collections(""));
        let empty_sets = live_bytes(&collections("held.push(new WeakSet());"));
        let sets = live_bytes(&collections("var s = new WeakSet(); s.add(k); held.push(s);"));
        let maps = live_bytes(&collections("var m = new WeakMap(); m.set(k, i); held.push(m);"));
        let per = |bytes: usize, base: usize| (bytes as f64 - base as f64) / N as f64;
        println!("new WeakSet() with no entry: {:.1} bytes", per(empty_sets, plain));
        println!("WeakSet holding one live key (set, entry, sentinel, key's table): {:.1} bytes", per(sets, plain));
        println!("WeakMap holding one live key and a number: {:.1} bytes", per(maps, plain));
        let registry = |body: &str| format!(
            "var keys = [], r = new FinalizationRegistry(function () {{}}); \
             for (var i = 0; i < {N}; i++) {{ var k = {{}}; keys.push(k); {body} }}"
        );
        let base = live_bytes(&registry(""));
        println!("FinalizationRegistry registration, live target: {:.1} bytes", per(live_bytes(&registry("r.register(k, i);")), base));
        println!("... with an unregister token: {:.1} bytes", per(live_bytes(&registry("var t = {}; keys.push(t); r.register(k, i, t);")) , live_bytes(&registry("var t = {}; keys.push(t);"))));
        // Programs whose live heap should not change with the weak-key design.
        let splay = std::fs::read_to_string("vendor/javascript-zoo/bench/splay.js").unwrap();
        let start = splay.rfind("BenchmarkSuite.RunSuites(").unwrap();
        let driver = format!(
            "{}\nBenchmarkSuite.ResetRNG(); var b = BenchmarkSuite.suites[0].benchmarks[0]; \
             b.Setup(); for (var r = 0; r < 20; r++) b.run();",
            &splay[..start]
        );
        println!("splay live bytes after 20 runs (no TearDown): {}", live_bytes(&driver));
        println!(
            "200k {{x,y}} objects live: {}",
            live_bytes("var keep = []; for (var i = 0; i < 200000; i++) keep.push({x:i,y:i});")
        );
        println!(
            "100k closures live: {}",
            live_bytes(
                "var keep = []; for (var i = 0; i < 100000; i++) keep.push((function(j){ return function(){ return j; }; })(i));"
            )
        );
        println!(
            "100k plain functions live: {}",
            live_bytes("var keep = []; for (var i = 0; i < 100000; i++) keep.push(function(){});")
        );
    }

    /// Nanoseconds a full collection takes with 100,000 live WeakSets, with
    /// and without an entry (and so a sentinel `externref` and a key table).
    #[test]
    #[ignore]
    fn sentinel_collection_cost() {
        const K: usize = 100_000;
        let per_collection = |body: &str| -> f64 {
            let source = format!(
                "var keys = [], held = []; for (var i = 0; i < {K}; i++) {{ var k = {{}}; keys.push(k); {body} }}"
            );
            let artifact = crate::compile_javascript(&source).unwrap();
            let engine = crate::host::engine(false).unwrap();
            let module = Module::new(&engine, &artifact.wasm).unwrap();
            let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
            store.gc(None).unwrap();
            let start = std::time::Instant::now();
            for _ in 0..50 {
                store.gc(None).unwrap();
            }
            start.elapsed().as_nanos() as f64 / 50.0
        };
        let plain = per_collection("held.push(new WeakSet());");
        let keyed = per_collection("var s = new WeakSet(); s.add(k); held.push(s);");
        println!(
            "collection with {K} live WeakSets: {:.2} ms; with an entry each (sentinel, key table): {:.2} ms; {:.0} ns per entry",
            plain / 1e6,
            keyed / 1e6,
            (keyed - plain) / K as f64
        );
    }
}

/// WeakMap and WeakSet entries live on their keys, so dropped keys must not
/// accumulate in a long-lived collection (trunk held every key and value).
#[cfg(test)]
mod weak_entry_collection {
    use wasmtime::Module;

    /// Run `source`, collect, and return (live bytes, GC heap capacity).
    fn measure(source: &str) -> (usize, usize) {
        let artifact = crate::compile_javascript(source).unwrap();
        let engine = crate::host::engine(false).unwrap();
        let module = Module::new(&engine, &artifact.wasm).unwrap();
        let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
        let capacity = store.gc_heap_capacity();
        store.gc(None).unwrap();
        (store.gc_heap_allocated_bytes(), capacity)
    }

    const SETUP: &str = "var cache = new WeakMap(), seen = new WeakSet(), kept = [];\n";
    const CHURN: &str = r#"
        function churn(make, count) {
          for (var i = 0; i < count; i++) {
            var key = make(i);
            cache.set(key, { key: key, data: [i, i, i, i] });   // the value refers to its key
            seen.add(key);
          }
        }
        churn(function (i) { return { payload: i }; }, 100000);
        churn(function (i) { return [i, i]; }, 60000);
        churn(function (i) { return function () { return i; }; }, 40000);
        churn(function (i) { return Symbol('s' + i); }, 40000);
        churn(function (i) { return new Promise(function () {}); }, 40000);
        churn(function (i) { return (function () { return arguments; })(i); }, 20000);
    "#;

    #[test]
    fn entries_of_dropped_keys_are_collected() {
        let (empty, _) = measure(SETUP);
        let (churned, capacity) = measure(&format!("{SETUP}{CHURN}"));
        // 300,000 entries (roughly 200 MB of keys, values and tables) were
        // allocated; none may survive, and the heap must not have grown.
        eprintln!("live after churn: {churned} (empty program: {empty}), capacity {capacity}");
        assert!(churned <= empty + 64 * 1024, "{churned} bytes live, {empty} without the churn");
        assert!(capacity <= 16 * 1024 * 1024, "the GC heap grew to {capacity} bytes");
    }

    #[test]
    fn entries_of_live_keys_survive_and_dead_ones_do_not() {
        let (empty, _) = measure(&format!("{SETUP}for (var i = 0; i < 1000; i++) kept.push({{}});"));
        let (live, _) = measure(&format!(
            "{SETUP}for (var i = 0; i < 1000; i++) kept.push({{}});\n\
             for (var i = 0; i < 1000; i++) cache.set(kept[i], [i]);\n{CHURN}\n\
             for (var i = 0; i < 1000; i++) if (cache.get(kept[i])[0] !== i) throw new Error('lost ' + i);"
        ));
        // Only the 1,000 live keys' entries remain: well under 1 KiB each.
        eprintln!("1000 live entries: {} bytes", live - empty);
        assert!(live > empty && live - empty < 1000 * 1024, "{live} {empty}");
    }

    /// Run `source`, collect, and return (live bytes, GC heap capacity, stdout).
    fn run(source: &str) -> (usize, usize, String) {
        let artifact = crate::compile_javascript(source).unwrap();
        let engine = crate::host::engine(false).unwrap();
        let module = Module::new(&engine, &artifact.wasm).unwrap();
        let (mut store, _instance) = crate::host::initialize(&engine, &module, false).unwrap();
        let capacity = store.gc_heap_capacity();
        store.gc(None).unwrap();
        let output = String::from_utf8(store.data().stdout.clone()).unwrap();
        (store.gc_heap_allocated_bytes(), capacity, output)
    }

    /// Touch every key once more after a collection, so each table drops the
    /// pairs of collections the collector has found dead (the work tables
    /// otherwise do lazily, the next time they are used).
    const SETTLE: &str = r#"
        function settle(keys) {
          JAWSM.collectGarbage();
          var probe = new WeakSet();
          for (var i = 0; i < keys.length; i++) probe.add(keys[i]);
          return probe;
        }
    "#;

    // The pattern that leaked before sentinels: a collection created per call
    // over keys that outlive the call.
    const WALK: &str = r#"
        function Node(i) { this.i = i; this.next = null; this.other = null; }
        var nodes = [];
        for (var i = 0; i < 500; i++) nodes.push(new Node(i));
        for (var i = 0; i < 500; i++) { nodes[i].next = nodes[(i + 1) % 500]; nodes[i].other = nodes[(i * 7 + 3) % 500]; }
        function walk(root) {
          var seen = new WeakSet(), stack = [root], count = 0;
          while (stack.length) {
            var node = stack.pop();
            if (seen.has(node)) continue;
            seen.add(node); count++;
            stack.push(node.next, node.other);
          }
          return count;
        }
    "#;

    #[test]
    fn a_collection_per_call_over_long_lived_keys_stays_bounded() {
        let (empty, _, _) = run(&format!("{SETTLE}{WALK}var keep = settle(nodes);"));
        let (walked, capacity, _) = run(&format!(
            "{SETTLE}{WALK}var total = 0; for (var call = 0; call < 6000; call++) total += walk(nodes[call % 500]);\n\
             if (total !== 3000000) throw new Error('walk ' + total);\nvar keep = settle(nodes);"
        ));
        // 3,000,000 insertions into 500 tables: the entries of the 6,000 dead
        // sets are gone once the tables are touched again.
        eprintln!("walk: live {walked} bytes, {empty} without the calls, capacity {capacity}");
        assert!(walked <= empty + 128 * 1024, "{walked} bytes live, {empty} without the calls");
        assert!(capacity <= 16 * 1024 * 1024, "the GC heap grew to {capacity} bytes");
    }

    #[test]
    fn dead_collections_leave_nothing_on_a_live_key() {
        let program = |count: usize| format!(
            "{SETTLE}var key = {{}}; for (var i = 0; i < {count}; i++) new WeakSet([key]); var keep = settle([key]);"
        );
        let (base, _, _) = run(&format!("{SETTLE}var key = {{}}; var keep = settle([key]);"));
        let (some, _, _) = run(&program(20_000));
        let (more, _, _) = run(&program(40_000));
        // What remains is the slot table, sized by the collections that were
        // unreachable between two collections; it does not grow with the count.
        eprintln!("left by 20,000 / 40,000 dead collections: {} / {} bytes", some as i64 - base as i64, more as i64 - base as i64);
        assert!(more <= some + 2048, "{some} then {more}");
        assert!(some <= base + 256 * 1024, "{some} {base}");
    }

    #[test]
    fn registered_targets_run_their_callbacks_and_release_their_cells() {
        let source = |targets: usize| format!(
            "var cleaned = 0, sum = 0;\n\
             var registry = new FinalizationRegistry(function (held) {{ cleaned++; sum += held; }});\n\
             var tokens = [];\n\
             (function () {{ for (var i = 0; i < {targets}; i++) {{ var token = i % 4 === 0 ? {{}} : undefined;\n\
               registry.register({{ i: i }}, i, token); if (token) tokens.push(token); }} }})();\n\
             for (var i = 0; i < tokens.length; i += 2) registry.unregister(tokens[i]);\n\
             JAWSM.collectGarbage();\n\
             var last = new FinalizationRegistry(function () {{ print(cleaned + ' ' + sum); }});\n\
             (function () {{ last.register({{}}, 0); }})(); JAWSM.collectGarbage();"
        );
        let (_, _, none) = run(&source(0));
        assert_eq!(none, "0 0\n");
        let n: usize = 100_000;
        let (live, capacity, output) = run(&source(n));
        // Every fourth target has a token; every second token is unregistered.
        let unregistered: Vec<usize> = (0..n).filter(|i| i % 4 == 0).step_by(2).collect();
        let expected_count = n - unregistered.len();
        let expected_sum: usize = (0..n).sum::<usize>() - unregistered.iter().sum::<usize>();
        eprintln!("registry: {output:?} live {live} capacity {capacity}");
        assert_eq!(output, format!("{expected_count} {expected_sum}\n"));
        assert!(capacity <= 128 * 1024 * 1024, "the GC heap grew to {capacity} bytes");
    }
}
