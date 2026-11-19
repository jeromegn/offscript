//! Each prefix adds one operation to the preceding loop. Differences include the
//! compiler's response to the changed body. Totals are measured independently.
use super::*;

fn factory(step: usize, redux: bool, query: bool) -> String {
    let mut body = String::from("function make(kind, config, supplied) {");
    body.push_str(if redux { "var name;" } else { "" });
    body.push_str(if step >= 1 {
        "const result={};"
    } else {
        "const result=config;"
    });
    body.push_str(if step >= 2 {
        "let key=supplied===undefined?null:''+supplied;
         if(config.key!==undefined)key=''+config.key;
         const ref=config.ref===undefined?null:config.ref;"
    } else {
        "let key=null,ref=null;"
    });
    if step >= 3 {
        let binding = if redux { "name" } else { "const name" };
        body.push_str(&format!("for({binding} in config){{"));
        if step >= 4 && query {
            body.push_str("if(!own.call(config,name))continue;");
        }
        if step >= 5 {
            if query {
                body.push_str("if(reserved.hasOwnProperty(name))continue;");
            } else {
                body.push_str("if(name==='key')continue;");
            } // Only reserved key in these inputs.
        }
        if step >= 6 {
            body.push_str("const value=config[name];");
        }
        if step >= 7 {
            body.push_str("result[name]=value;");
        }
        body.push('}');
        if step >= 8 {
            let inputs = if redux {
                "defaults"
            } else {
                "kind.defaultProps"
            };
            body.push_str("if(kind&&kind.defaultProps){");
            if redux {
                body.push_str("const defaults=kind.defaultProps;");
            }
            body.push_str(&format!("for({binding} in {inputs}){{"));
            if step >= 9 {
                body.push_str(&format!(
                    "if(result[name]===undefined)result[name]={inputs}[name];"
                ));
            }
            body.push_str("}}");
        }
    }
    if step >= 10 {
        body.push_str("return {marker,type:kind,key,ref,props:result,owner:owner.current};");
    } else {
        body.push_str("return result;");
    }
    format!("(()=>{{{body}}}return (i,j)=>make(kind,inputs[j],undefined)}})()")
}

fn update(step: usize, alternating: bool) -> String {
    let mut body = String::from("function update(node,type,next){");
    if step >= 1 {
        body.push_str(
            "const inst=node.instance, prev=node.previous, state=node.state, ctx=type.contextType;",
        );
    }
    if step >= 2 {
        body.push_str("inst.props=prev;inst.state=state;");
    }
    if step >= 3 {
        body.push_str("const fresh=typeof type.derive==='function'||typeof inst.snapshot==='function';
            if(!fresh&&prev!==next){if(typeof inst.beforeReceive==='function')inst.beforeReceive(next,ctx);
            if(typeof inst.receive==='function')inst.receive(next,ctx);}");
    }
    if step >= 4 {
        body.push_str("if(prev!==next&&typeof inst.shouldComponentUpdate==='function'&&inst.shouldComponentUpdate(next,state,ctx)){
        if(typeof inst.componentDidUpdate==='function')node.flags|=4;}");
    }
    // Advance the previous-props field in every prefix so they exercise
    // the same branches. The complete routine also updates the instance.
    if step >= 5 {
        body.push_str("node.previous=inst.props=next;inst.context=ctx;");
    } else {
        body.push_str("node.previous=next;");
    }
    body.push_str("return node.flags;}");
    let next = if alternating {
        "inputs[(i&4)?j:(j===99?0:j+1)]"
    } else {
        "inputs[(j===99?0:j+1)]"
    };
    format!("(()=>{{{body}return (i,j)=>update(nodes[j],klass,{next})}})()")
}

#[test]
#[ignore = "linked Browser JSX factory and class-update PMU measurements"]
fn jsx_loop_costs() {
    let mut fixture = wrapper_page();
    let promoted = std::env::var("FERROSCRIPT_TIER_THRESHOLD").as_deref() == Ok("2");
    if promoted {
        crate::dynamic::enable_background_tier_up_workers(
            &mut fixture.store,
            64,
            1,
            true,
            crate::units::script_module,
        )
        .unwrap();
    }
    let mut rows = vec![("control".to_owned(), "(i,j)=>j".to_owned())];
    for (family, redux) in [("factory", false), ("redux", true)] {
        for step in 0..=10 {
            rows.push((format!("{family}-{step}"), factory(step, redux, true)));
        }
        rows.push((format!("{family}-no-own"), factory(10, redux, false)));
    }
    for (series, alt) in [("update", false), ("changed", true)] {
        for step in 0..=5 {
            rows.push((format!("{series}-{step}"), update(step, alt)));
        }
    }
    for (name, body) in [
        (
            "enum-empty",
            "(i,j)=>{let last;for(const k in empty)last=k;return last}",
        ),
        (
            "enum-five",
            "(i,j)=>{let last;for(const k in five)last=k;return last}",
        ),
        (
            "read-key",
            "(i,j)=>{let last;for(const k in five)last=five[k];return last}",
        ),
        (
            "read-named",
            "(i,j)=>{let last;for(const k in five)last=five.red;return last}",
        ),
        (
            "write-key",
            "(i,j)=>{for(const k in five)five[k]=j;return j}",
        ),
        (
            "write-named",
            "(i,j)=>{for(const k in five)five.red=j;return j}",
        ),
        ("enum-own-control", "(i,j)=>{let n=0;const o=inputs[j];for(const k in o){if(k!==undefined)++n}return n}"),
        ("enum-own-call", "(i,j)=>{let n=0;const o=inputs[j];for(const k in o){if(own.call(o,k))++n}return n}"),
        ("str-key", "(i,j)=>''+inputs[j].theme"),
        ("str-base", "(i,j)=>inputs[j].theme"),
        ("num-key", "(i,j)=>''+inputs[j].key"),
        ("num-base", "(i,j)=>inputs[j].key"),
    ] {
        rows.push((name.to_owned(), body.to_owned()));
    }
    let source = include_str!("jsx_workload.js").replace(
        "/* OPERATIONS */",
        &rows
            .iter()
            .map(|(_, b)| b.as_str())
            .collect::<Vec<_>>()
            .join(","),
    );
    measure(&mut fixture, &source, &rows, promoted);
}

// Only the linked entry's execution is inside the PMU interval. In particular
// tier installation, host calls that select a row and explicit GC are outside.
fn measure(f: &mut PolicyFixture, source: &str, rows: &[(String, String)], promoted: bool) {
    let census = std::env::var_os("FERROSCRIPT_JSX_ALLOCATIONS").is_some();
    let iterations = if census { 32 } else { 8192 };
    let types = if census {
        f.store.enable_gc_diagnostics();
        f.script(&source.replace("i < 8192", "i < 32"));
        ["new_number", "new_scope", "create_object"].map(|name| {
            let func = f.runtime.get_func(&mut f.store, &format!("func/{name}")).unwrap();
            let ty = func.ty(&f.store).result(0).unwrap();
            f.store.gc_heap_type_id(ty.unwrap_ref().heap_type()).unwrap()
        })
    } else {
        f.script(source);
        [0; 3]
    };
    let totals = |f: &PolicyFixture| {
        let objects = f.store.gc_heap_object_statistics().unwrap();
        types.map(|id| objects.iter().find(|r| r.0 == id).map_or(0, |r| r.1))
    };
    let unit = js::compile_script_unit(&mut f.store, "bench.run();void 0;").unwrap();
    let module = crate::units::script_module(f.store.engine(), &unit.wasm, true).unwrap();
    let entry = js::link_script_unit(&mut f.store, &unit, &module).unwrap();
    let shapes = f
        .runtime
        .get_global(&mut f.store, "global/fs_property_shape_count")
        .unwrap();
    let mut perf = counter();
    for (index, (name, _)) in rows.iter().enumerate() {
        let mut samples = Vec::new();
        let warmups = if promoted { 2 } else { 1 };
        let mut shape_deltas = Vec::new();
        for batch in 0..warmups + 3 {
            f.script(&format!("bench.prep({index});"));
            f.store.gc(None).unwrap();
            let initial = shapes.get(&mut f.store).i32().unwrap();
            let initial_heap = (census && batch == warmups + 2)
                .then(|| (totals(f), f.store.gc_heap_allocated_bytes(), collection_count(f)));
            let before = count(&mut perf);
            entry
                .call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                .unwrap();
            let elapsed = count(&mut perf) - before;
            if let Some((initial_types, initial_bytes, collections)) = initial_heap {
                assert_eq!(collection_count(f), collections, "collection during {name} census");
                let delta = totals(f).into_iter().zip(initial_types).map(|(end, start)| end - start)
                    .collect::<Vec<_>>();
                eprintln!("jsx-alloc {name} iterations {iterations} bytes {} numbers {} scopes {} objects {}",
                    f.store.gc_heap_allocated_bytes() - initial_bytes, delta[0], delta[1], delta[2]);
            }
            shape_deltas.push(shapes.get(&mut f.store).i32().unwrap() - initial);
            if promoted {
                crate::dynamic::finish_tier_up(&mut f.store).unwrap();
            }
            if batch >= warmups {
                samples.push(elapsed / iterations);
            }
        }
        assert!(
            shape_deltas[warmups..].iter().all(|&delta| delta == 0),
            "{name} kept creating layouts after warm-up: {shape_deltas:?}"
        );
        samples.sort_unstable();
        eprintln!("jsx-loop {name} {}", samples[1]);
        eprintln!("jsx-shapes {name} {shape_deltas:?}");
    }
    if promoted {
        let installed = crate::dynamic::take_tier_up_totals(&mut f.store).installations;
        eprintln!("installed {installed} background promotions");
        assert!(installed > 0);
    }
}

// These loops time the cursor itself. Holding the target outside the loop
// separates preparation, a yielded name and the final unsuccessful step.
#[test]
#[ignore = "linked Browser enumeration phases and allocation traffic"]
fn jsx_iterator_phases() {
    let mut f = wrapper_page();
    f.store.enable_gc_diagnostics();
    f.script("globalThis.enumPhaseObject={one:1,two:2,three:3,four:4,five:5};");
    let global = f.global();
    let target = f.get(global, "enumPhaseObject");
    let mut imports = Vec::new();
    // Wasmtime checks the canonical GC return type of a direct import.
    // Use the same recursive type groups as the linked Browser unit.
    let mut decls = crate::units::on_compiler_thread(|| {
        let runtime = crate::units::runtime(crate::units::Variant::Browser, Default::default())?;
        Ok(runtime.manifest.types.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>().join("\n"))
    }).unwrap();
    let native = if f
        .runtime
        .get_func(&mut f.store, "func/fs_for_in_native_keys")
        .is_some()
    {
        "local.get $target call $fs_for_in_native_keys drop"
    } else {
        "local.get $target local.get $target call $fs_for_in_strategy call $fs_get_enumerable_property_names_with_strategy drop"
    };
    for (name, extra, result) in [
        ("fs_for_in_iterator_new", "", "anyref"),
        ("fs_for_in_iterator_next", "", "anyref"),
        ("fs_for_in_native_keys", "", "anyref"),
        ("fs_for_in_strategy", "", "i32"),
        (
            "fs_get_enumerable_property_names_with_strategy",
            " i32",
            "(ref $StringArray)",
        ),
    ] {
        if let Some(func) = f.runtime.get_func(&mut f.store, &format!("func/{name}")) {
            imports.push(wasmtime::Extern::Func(func));
            decls.push_str(&format!(r#"(import "runtime" "{name}" (func ${name} (param anyref{extra}) (result {result})))"#));
        }
    }
    let mut funcs = String::new();
    let stages = [
        ("base", 0),
        ("prepare", 0),
        ("cursor", 0),
        ("first", 1),
        ("five", 5),
        ("done", 6),
    ];
    for (name, steps) in stages {
        let body = match name {
            "base" => String::new(),
            "prepare" => native.to_owned(),
            _ => format!(
                "local.get $target call $fs_for_in_iterator_new local.set $iter {}",
                "local.get $iter call $fs_for_in_iterator_next drop ".repeat(steps)
            ),
        };
        funcs.push_str(&format!(
            r#"(func (export "{name}") (param $target anyref) (param $n i32) (local $iter anyref)
            loop $repeat {body} local.get $n i32.const 1 i32.sub local.tee $n br_if $repeat end)"#
        ));
    }
    let module =
        wasmtime::Module::new(f.store.engine(), format!("(module {decls}{funcs})")).unwrap();
    let instance = wasmtime::Instance::new(&mut f.store, &module, &imports).unwrap();
    let mut perf = counter();
    for (name, _) in stages {
        let run = instance.get_func(&mut f.store, name).unwrap();
        let mut samples = Vec::new();
        for batch in 0..4 {
            f.store.gc(None).unwrap();
            let before = count(&mut perf);
            run.call(&mut f.store, &[target, wasmtime::Val::I32(2048)], &mut [])
                .unwrap();
            let elapsed = count(&mut perf) - before;
            if batch > 0 {
                samples.push(elapsed / 2048);
            }
        }
        samples.sort_unstable();
        f.store.gc(None).unwrap();
        let collections = collection_count(&f);
        let before = f.store.gc_heap_allocated_bytes();
        run.call(&mut f.store, &[target, wasmtime::Val::I32(32)], &mut [])
            .unwrap();
        let bytes = f
            .store
            .gc_heap_allocated_bytes()
            .checked_sub(before)
            .filter(|_| collection_count(&f) == collections);
        eprintln!(
            "jsx-phase {name} {} bytes {:?}",
            samples[1],
            bytes.map(|n| n / 32)
        );
    }
}
