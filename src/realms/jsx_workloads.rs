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

fn update(step: usize, alternating: bool, reads: usize) -> String {
    let mut body = String::from("function update(node,type,next){");
    if step >= 1 {
        let fields = ["inst=node.instance", "prev=node.previous", "state=node.state", "ctx=type.contextType"];
        body.push_str("const ");
        body.push_str(&fields[..reads].join(", "));
        body.push(';');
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
            rows.push((format!("{series}-{step}"), update(step, alt, 4)));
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
        ("int-base", "(i,j)=>j"),
        ("int-left", "(i,j)=>''+j"),
        ("int-right", "(i,j)=>j+''"),
        ("int-string", "(i,j)=>String(j)"),
        ("int-template", "(i,j)=>`${j}`"),
        ("int-method", "(i,j)=>j.toString()"),
        ("int-property", "(i,j)=>numericObject[j]"),
        ("text-base", "()=>texts.a"),
        ("text-two", "()=>{const a=texts.a,b=texts.b;return b}"),
        ("eq-ref", "()=>texts.a===texts.a"),
        ("eq-names", "()=>'red'===inputs[0].theme"),
        ("eq-different", "()=>texts.a===texts.b"),
        ("eq-copy", "()=>texts.a===texts.copy"),
        ("switch", "()=>{switch(texts.a){case 'red':return 1;case 'green':return 2;default:return 3}}"),
        ("concat", "()=>texts.a+texts.b"),
        ("rope-equal", "()=>texts.long+texts.a===texts.longKey"),
        ("rope-key", "()=>texts[texts.long+texts.a]"),
        ("length", "()=>texts.a.length"),
        ("char-code", "(i,j)=>texts.a.charCodeAt(j&3)"),
        ("char-index", "(i,j)=>texts.a[j&3]"),
        ("index-of", "()=>texts.a.indexOf('ee')"),
        ("slice", "()=>texts.a.slice(1,3)"),
        ("substring", "()=>texts.a.substring(1,3)"),
        ("type-string", "()=>typeof texts.a==='string'"),
        ("empty-object", "()=>({})"),
        ("literal-six", "(i,j)=>({a:j,b:j,c:j,d:j,e:j,f:j})"),
        ("adds-empty", "(i,j)=>{const x={};for(const k in five){}return x}"),
        ("adds-five", "(i,j)=>{const x={};for(const k in five)x[k]=j;return x}"),
    ] {
        rows.push((name.to_owned(), body.to_owned()));
    }
    if std::env::var_os("FERROSCRIPT_JSX_PREFIXES").is_some() {
        for fields in 1..4 {
            rows.push((format!("update-read-{fields}"), update(1, false, fields)));
        }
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
    let collections = std::env::var_os("FERROSCRIPT_JSX_COLLECTIONS").is_some();
    if collections { f.store.enable_gc_diagnostics(); }
    eprintln!("jsx initial heap capacity {} bytes", f.store.gc_heap_capacity());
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
            let gc_before = collections.then(|| collection_count(f));
            let before = count(&mut perf);
            entry
                .call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                .unwrap();
            let elapsed = count(&mut perf) - before;
            if let Some(gc) = gc_before {
                eprintln!("jsx-gc {name} batch {batch} collections {} capacity {}", collection_count(f) - gc, f.store.gc_heap_capacity());
            }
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
    measure_phases(&mut f, instance, target, stages.iter().map(|r| r.0));
}

fn measure_phases<'a>(f: &mut PolicyFixture, instance: wasmtime::Instance, target: wasmtime::Val,
    names: impl Iterator<Item = &'a str>) {
    let mut perf = counter();
    for name in names {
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
        let collections = collection_count(f);
        let before = f.store.gc_heap_allocated_bytes();
        run.call(&mut f.store, &[target, wasmtime::Val::I32(32)], &mut [])
            .unwrap();
        let bytes = f
            .store
            .gc_heap_allocated_bytes()
            .checked_sub(before)
            .filter(|_| collection_count(f) == collections);
        eprintln!(
            "jsx-phase {name} {} bytes {:?}",
            samples[1],
            bytes.map(|n| n / 32)
        );
    }
}

// Matched argument loads and callback overhead for primitive operations. The
// host chooses the operands before the loop. None are compiler constants.
#[test]
#[ignore = "linked Browser primitive operation costs and GC allocation"]
fn jsx_operand_costs() {
    let mut fixture = wrapper_page();
    let promoted = std::env::var("FERROSCRIPT_TIER_THRESHOLD").as_deref() == Ok("2");
    if promoted {
        crate::dynamic::enable_background_tier_up_workers(
            &mut fixture.store, 64, 1, true, crate::units::script_module,
        ).unwrap();
    }
    let probes = [
        ("operand", "a", "a,b"), ("bool-control", "true", "a,b"),
        ("number-control", "j", "42,b"),
        ("index-base", "j&3", "a,b"),
        ("same", "a===b", "a,a"), ("canonical", "a===b", "names.red,names.red"),
        ("canonical-other", "a===b", "names.red,names.tan"),
        ("unequal", "a===b", "a,b"), ("equal-copy", "a===b", "a,copy"),
        ("two-pieces", "a+b", "a,b"), ("two-literals", "a+b", "'green','greed'"),
        ("switch-string", "choose(a)", "a,b"), ("switch-call", "identity(a)", "a,b"),
        ("rope", "a+b", "a,long"), ("rope-compare", "(a+b)===pattern", "a,long"),
        ("rope-index", "keys[a+b]", "a,long"), ("reuse-rope", "a===b", "rope,pattern"),
        ("length-read", "a.length", "a,b"), ("char-code-at", "a.charCodeAt(j&3)", "a,b"),
        ("char-at-index", "a[j&3]", "a,b"), ("index-of", "a.indexOf(b)", "a,'ee'"),
        ("slice-short", "a.slice(1,3)", "a,b"), ("substring-short", "a.substring(1,3)", "a,b"),
        ("type-string", "typeof a==='string'", "a,b"),
        ("left-empty", "''+a", "42,b"), ("right-empty", "a+''", "42,b"),
        ("int-ctor", "String(a)", "42,b"), ("int-method", "a.toString()", "42,b"),
        ("int-template", "`${a}`", "42,b"), ("int-key", "a[b]", "indices,42"),
        ("decimal-key", "a[b]", "indices,'42'"),
    ];
    let rows: Vec<_> = probes.iter().map(|&(name, value, input)| {
        (name.to_owned(), format!("[(a,b,j)=>{value},{input}]"))
    }).collect();
    let source = r#"
    var bench = (() => {
        const a='xgreen'.slice(1), b='xgreed'.slice(1), copy='green!'.slice(0,5);
        const long='z'.repeat(100), rope=a+long, pattern=(a+long+'!').slice(0,-1);
        const keys={}, indices={42:'answer'}, names={};
        keys[pattern]=1;
        for(const k in {red:1,tan:2}) names[k]=k;
        function choose(s){switch(s){case 'rose':return 1;case 'green':return 2;default:return 3;}}
        function identity(s){return s;}
        const operations=[OPS], out=new Array(128);
        let fn,left,right;
        return {prep(index){const x=operations[index];fn=x[0];left=x[1];right=x[2];},
            run(){for(let i=0;i < 8192;++i)out[i&127]=fn(left,right,i);return out[0];}};
    })();"#.replace("OPS", &rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(","));
    measure(&mut fixture, &source, &rows, promoted);
}

// Keep operands outside the measured entry. The branch arm returns an integer
// so a value comparison and the condition of an actual JS branch are distinct.
#[test]
#[ignore = "linked Browser equality, type and truth tests in both execution tiers"]
fn equality_operand_costs() {
    let promoted = std::env::var("FERROSCRIPT_TIER_THRESHOLD").as_deref() == Ok("2");
    let mut rows = Vec::new();
    let mut add = |name: String, expr: &str, inputs: &str| {
        // Both arms use the same callback ABI. A shared side exit rules out
        // projection of a trivial control callback by the interpreter.
        for (form, branch) in [("value",false), ("branch",true)] {
            for (suffix, condition) in [("test",expr), ("control","answer")] {
                let body = if branch {
                    format!("if ({condition}) return 7; return 8;")
                } else { format!("return {condition};") };
                rows.push((format!("{name}/{form}/{suffix}"),
                    format!("[(a,b,answer)=>{{if(b===guard)throw b;{body}}},{inputs},(a,b)=>({expr})]")));
            }
        }
    };
    for (label, inputs) in [
        ("object-same","one,one"), ("object-other","one,two"), ("function","C,C"),
        ("string-same","text,text"), ("string-copy","text,copy"), ("rope","rope,flat"),
        ("integer","7,7"), ("integer-other","7,8"), ("double","3.5,3.5"),
        ("double-other","3.5,4.5"), ("nan","nan,nan"), ("zero","zero,-zero"),
        ("bigint","large,another"), ("symbol","sym,sym")
    ] {
        for (op, expr) in [("eq","a===b"),("ne","a!==b")] {
            add(format!("{op}/{label}"),expr,inputs);
        }
    }
    for (kind,input) in [("canonical","key"), ("copy","text"), ("different","'greed'"),
                         ("short","'no'"), ("object","one")] {
        for (op,expr) in [("eq","a==='green'"),("ne","a!=='green'")] {
            add(format!("{op}/literal-{kind}"),expr,&format!("{input},two"));
        }
    }
    for (label,inputs) in [("hit-1","child,C"),("hit-3","deep,C"),
                          ("miss-1","one,C"),("miss-3","deep,D")] {
        add(format!("instanceof/{label}"),"a instanceof b",inputs);
    }
    for (kind,input) in [
        ("object","one"),("array","arr"),("function","C"),("proxy","callable"),
        ("string","text"),("empty","''"),("integer","7"),("zero","0"),("double","3.5"),
        ("nan","nan"),("true","true"),("false","false"),("null","null"),
        ("undefined","void 0"),("symbol","sym"),("bigint","large"),("zero-bigint","0n"),
    ] {
        let inputs=format!("{input},two");
        for (op,expr) in [
            ("eq-undefined","a===undefined"),("ne-undefined","a!==undefined"),
            ("eq-null","a===null"),("ne-null","a!==null"),
            ("eq-true","a===true"),("ne-false","a!==false"),
            ("loose-null","a==null"),("loose-not-null","a!=null"),("array","Array.isArray(a)"),
            ("not","!a"),("truth","!!a"),("and","a&&b"),("or","a||b"),("coalesce","a??b"),
            ("operand","a"),
        ] { add(format!("{op}/{kind}"),expr,&inputs); }
        for tag in ["string","function","object","number","undefined"] {
            add(format!("typeof-{tag}/{kind}"), &format!("typeof a==='{tag}'"), &inputs);
        }
    }
    // Use separate units for modest batches so measured callbacks have the
    // same warm-up opportunity even with a small background compiler queue.
    if let Ok(filter) = std::env::var("FERROSCRIPT_EQUALITY_ROW") {
        rows.retain(|(name,_)| name.starts_with(&filter));
        assert!(!rows.is_empty(), "no matching equality rows");
    }
    for batch in rows.chunks(64) {
        let mut fixture = wrapper_page();
        if promoted {
            crate::dynamic::enable_background_tier_up_workers(
                &mut fixture.store, 64, 1, true, crate::units::script_module,
            ).unwrap();
        }
        let ops = batch.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(",");
        let source = r#"var bench=(()=>{
            function C() {} function D() {}
            const one={},two={},arr=[],child=new C(),deep=Object.create(Object.create(child)),
                text='xgreen'.slice(1),copy='green!'.slice(0,5),long='a'.repeat(100),
                rope=text+long,flat=(rope+'!').slice(0,-1),sym=Symbol(),zero=0,nan=NaN,
                large=12345678901234567890n,another=large+0n,callable=new Proxy(C,{});
            let key;for(key in {green:1}){}
            const guard={},ops=[OPS],out=new Array(128);let fn,left,right,answer;
            return {prep(i){const row=ops[i];fn=row[0];left=row[1];right=row[2];answer=row[3](left,right)},run(){
                for(let i=0;i < 8192;++i)out[i&127]=fn(left,right,answer);
                return out[0];}};
        })();"#.replace("OPS",&ops);
        measure(&mut fixture, &source, batch, promoted);
    }
}

/// Compare already emitted application units in one compiler, with the same
/// settings and allocator. Each group contains the same unit from each branch.
#[test]
#[ignore = "cold native compilation costs for groups of emitted Wasm files"]
fn equality_unit_compilation_costs() {
    let manifest = std::env::var("FERROSCRIPT_EQUALITY_COMPILE_UNITS").unwrap();
    let groups: Vec<Vec<std::path::PathBuf>> =
        serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
    let mut config = crate::runtime_config();
    config.parallel_compilation(false);
    let inlining = if std::env::var_os("FERROSCRIPT_EQUALITY_NOINLINE").is_some() {
        wasmtime::Inlining::No
    } else { wasmtime::Inlining::Yes };
    config.compiler_inlining(inlining);
    let engine = wasmtime::Engine::new(&config).unwrap();
    let mut instructions = counter();
    for files in groups {
        let units: Vec<_> = files.iter().map(|p| fs::read(p).unwrap()).collect();
        for round in 0..=2 * files.len() {
            for j in 0..files.len() {
                // Rotate starting positions and reverse the second block.
                let i = (j + round) % files.len();
                let i = if round > files.len() { files.len() - i - 1 } else { i };
                let cpu_start = thread_ns();
                let before = count(&mut instructions);
                let module = wasmtime::Module::new(&engine, &units[i]).unwrap();
                let elapsed = count(&mut instructions) - before;
                let cpu_ns = thread_ns() - cpu_start;
                if round != 0 {
                    eprintln!("compile-unit {} {elapsed} {cpu_ns}ns", files[i].display());
                }
                drop(module);
            }
        }
    }
}

// Preparing a fresh right operand for every operation keeps a prior successful
// comparison from sharing its backing array with the next operand. Escaped JSON
// strings with units above ASCII allocate even for the one-unit case.
#[test]
#[ignore = "linked Browser comparison of independent one- and two-byte strings"]
fn equality_text_costs() {
    let promoted = std::env::var("FERROSCRIPT_TIER_THRESHOLD").as_deref() == Ok("2");
    let mut fixture = wrapper_page();
    if promoted {
        crate::dynamic::enable_background_tier_up_workers(
            &mut fixture.store, 64, 1, true, crate::units::script_module,
        ).unwrap();
    }
    let loaded = std::env::var_os("FERROSCRIPT_EQUALITY_LOADED_LITERAL").is_some();
    let mut rows = Vec::new();
    for (width, common, other) in [("latin1", 'é', 'ñ'), ("utf16", 'λ', 'δ')] {
        for len in [1, 8, 64] {
            let left: String = std::iter::repeat_n(common, len).collect();
            let literal = serde_json::to_string(&left).unwrap();
            for relation in ["equal", "first", "last"] {
                let right: Vec<_> = (0..len).map(|i| {
                    if (relation == "first" && i == 0) || (relation == "last" && i + 1 == len) {
                        other
                    } else { common }
                }).collect();
                let encoded = |first: char, rest: String| {
                    serde_json::to_string(&format!(r#""\u{:04x}{}""#, first as u32, rest)).unwrap()
                };
                let a = encoded(common, left.chars().skip(1).collect());
                let b = encoded(right[0], right[1..].iter().collect());
                // A literal that was loaded as a value has lost the syntactic
                // literal specialization. Exercise both operand orders.
                let cases = if loaded {
                    [("loaded-left", "a===b".to_owned()), ("loaded-right", "b===a".to_owned())]
                } else {
                    [("pair", "a===b".to_owned()), ("literal", format!("b==={literal}"))]
                };
                let a = if loaded { literal.as_str() } else { a.as_str() };
                for (kind, expression) in cases {
                    for (form, body) in [("test", expression.as_str()), ("control", "answer")] {
                        rows.push((format!("text/{width}/{len}/{relation}/{kind}/{form}"), format!(
                            "[(a,b,answer)=>{{if(b===guard)throw b;return {body}}},{a},{b},{}]",
                            relation == "equal"
                        )));
                    }
                }
            }
        }
    }
    let operations = rows.iter().map(|row| row.1.as_str()).collect::<Vec<_>>().join(",");
    let source = r#"var bench=(()=>{
        const guard={}, ops=[OPS], out=new Array(128), right=new Array(8192);
        let fn,left,answer;
        return {prep(index) {
            const row=ops[index]; fn=row[0]; left=JSON.parse(row[1]); answer=row[3];
            if (fn(left,JSON.parse(row[2]),answer)!==answer) throw Error('text comparison');
            for(let i=0;i<right.length;++i) right[i]=JSON.parse(row[2]);
        },run() {
            for(let i=0;i < 8192;++i) out[i&127]=fn(left,right[i],answer);
            return out[0];
        }};
    })();"#.replace("OPS", &operations);
    let source = if loaded { source.replace("left=JSON.parse(row[1])", "left=row[1]") } else { source };
    measure(&mut fixture, &source, &rows, promoted);
}

#[test]
#[ignore = "linked Browser object construction phases"]
fn jsx_build_phases() {
    let mut f = wrapper_page();
    f.store.enable_gc_diagnostics();
    f.script("globalThis.buildSource={theme:1};");
    let global = f.global();
    let source = f.get(global, "buildSource");
    let mut wat = crate::units::on_compiler_thread(|| {
        let r = crate::units::runtime(crate::units::Variant::Browser, Default::default())?;
        Ok(r.manifest.types.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>().join("\n"))
    }).unwrap();
    let mut imports = Vec::new();
    for (name, signature) in [
        ("create_object_literal","(param i32) (result (ref $Object))"),
        ("fs_for_in_native_keys","(param anyref) (result anyref)"),
        ("fs_property_transition","(param (ref $PropertyShape) i32) (result (ref null $PropertyShape))"),
        ("fs_compact_append","(param (ref $PropertyMap) (ref $PropertyShape) i32 anyref)"),
        ("fs_append_enumerated","(param (ref $Object) (ref $PropertyShape) i32 anyref) (result i32)"),
        ("fs_write_enumerated","(param anyref anyref anyref)"),
    ] {
        imports.push(wasmtime::Extern::Func(f.runtime.get_func(&mut f.store, &format!("func/{name}")).unwrap()));
        wat.push_str(&format!("(import \"r\" \"{name}\" (func ${name} {signature}))"));
    }
    wat.push_str("(global $keep (mut anyref) (ref.null any))");
    let phases = [
        ("empty",0,""), ("presized",4,""),
        ("transition",4,"local.get $root local.get $key call $fs_property_transition drop"),
        ("store",4,"local.get $o struct.get $Object $values i32.const 0 local.get $src array.set $PropertyValuesArray"),
        ("publish",4,"local.get $o struct.get $Object $values i32.const 0 local.get $src array.set $PropertyValuesArray
            local.get $o local.get $child struct.set $Object $shape local.get $o i32.const 1 struct.set $Object $size"),
        ("append-pre",4,"local.get $o local.get $child local.get $key local.get $src call $fs_compact_append"),
        ("append-grow",0,"local.get $o local.get $child local.get $key local.get $src call $fs_compact_append"),
        ("checked",0,"local.get $o local.get $root local.get $key local.get $src call $fs_append_enumerated drop"),
        ("full",0,"local.get $o local.get $text local.get $src call $fs_write_enumerated"),
        ("full-pre",4,"local.get $o local.get $text local.get $src call $fs_write_enumerated"),
    ];
    for (name, capacity, operation) in phases {
        wat.push_str(&format!(r#"(func (export "{name}") (param $src (ref $Object)) (param $n i32)
            (local $o (ref $Object)) (local $root (ref $PropertyShape)) (local $child (ref $PropertyShape))
            (local $key i32) (local $text anyref)
            local.get $src struct.get $Object $shape ref.as_non_null local.tee $child struct.get $PropertyShape $parent ref.as_non_null local.set $root
            local.get $child struct.get $PropertyShape $key local.set $key
            local.get $src call $fs_for_in_native_keys ref.cast (ref $StringArray) i32.const 0 array.get $StringArray local.set $text
            loop $again i32.const {capacity} call $create_object_literal local.set $o
                {operation} local.get $o global.set $keep
                local.get $n i32.const 1 i32.sub local.tee $n br_if $again end)"#));
    }
    let module = wasmtime::Module::new(f.store.engine(), format!("(module {wat})")).unwrap();
    let instance = wasmtime::Instance::new(&mut f.store, &module, &imports).unwrap();
    measure_phases(&mut f, instance, source, phases.iter().map(|r| r.0));
}

#[test]
#[ignore = "Browser decimal formatting, string equality and concatenation phases"]
fn jsx_string_phases() {
    let mut f = wrapper_page();
    f.store.enable_gc_diagnostics();
    f.script("globalThis.rawText={a:'xgreen'.slice(1),b:'xgreed'.slice(1),c:'green!'.slice(0,5)};");
    let global = f.global();
    let source = f.get(global, "rawText");
    let mut wat = crate::units::on_compiler_thread(|| {
        let r = crate::units::runtime(crate::units::Variant::Browser, Default::default())?;
        Ok(r.manifest.types.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>().join("\n"))
    }).unwrap();
    let mut imports = Vec::new();
    let formatter = if f.runtime.get_func(&mut f.store, "func/fs_format_integer").is_some() {
        "fs_format_integer"
    } else {
        "fs_integer_string"
    };
    for (local, name, signature) in [
        ("decimal","fs_integer_string","(param i32) (result (ref $String))"),
        ("digits",formatter,"(param i32) (result (ref $String))"),
        ("equal","fs_string_equals","(param (ref $String) (ref $String)) (result i32)"),
        ("strict","strict_equal","(param anyref anyref) (result i31ref)"),
        ("concat","fs_concat_string_values","(param anyref anyref) (result (ref $String))"),
    ] {
        imports.push(wasmtime::Extern::Func(f.runtime.get_func(&mut f.store, &format!("func/{name}")).unwrap()));
        wat.push_str(&format!("(import \"r\" \"{local}\" (func ${local} {signature}))"));
    }
    wat.push_str("(global $keep (mut anyref) (ref.null any))");
    let phases = [
        ("keep","local.get $a"), ("one-digit","i32.const 3 call $decimal"),
        ("two-digits","i32.const 42 call $decimal"), ("format-two","i32.const 42 call $digits"),
        ("three-digits","i32.const 223 call $decimal"), ("format-three","i32.const 223 call $digits"),
        ("same-bits","local.get $a local.get $a ref.eq ref.i31"),
        ("same-equal","local.get $a local.get $a call $equal ref.i31"),
        ("same-strict","local.get $a local.get $a call $strict"),
        ("different","local.get $a local.get $b call $equal ref.i31"),
        ("copy","local.get $a local.get $c call $equal ref.i31"),
        ("concat","local.get $a local.get $b call $concat"),
        // Isolate allocation and copying. Both source views have five
        // Latin-1 units. Slicing may have copied or retained their backing.
        ("allocate-ten", "i32.const 10 array.new_default $StringBytes"),
        ("two-bulk-copies", "i32.const 10 array.new_default $StringBytes local.tee $out
            i32.const 0 local.get $left local.get $lo i32.const 5 array.copy $StringBytes $StringBytes
            local.get $out i32.const 5 local.get $right local.get $ro i32.const 5 array.copy $StringBytes $StringBytes
            local.get $out"),
        ("two-unit-copies", "i32.const 10 array.new_default $StringBytes local.set $out
            i32.const 0 local.set $i
            loop $copy
                local.get $out local.get $i local.get $left local.get $i local.get $lo i32.add array.get_u $StringBytes array.set $StringBytes
                local.get $out local.get $i i32.const 5 i32.add local.get $right local.get $i local.get $ro i32.add array.get_u $StringBytes array.set $StringBytes
                local.get $i i32.const 1 i32.add local.tee $i i32.const 5 i32.lt_u br_if $copy
            end local.get $out"),
    ];
    for (name, op) in phases {
        wat.push_str(&format!(r#"(func (export "{name}") (param $src (ref $Object)) (param $n i32)
            (local $a (ref $String)) (local $b (ref $String)) (local $c (ref $String))
            (local $left (ref $StringBytes)) (local $right (ref $StringBytes)) (local $out (ref $StringBytes)) (local $i i32) (local $lo i32) (local $ro i32)
            local.get $src struct.get $Object $values i32.const 0 array.get $PropertyValuesArray ref.cast (ref $String) local.set $a
            local.get $src struct.get $Object $values i32.const 1 array.get $PropertyValuesArray ref.cast (ref $String) local.set $b
            local.get $src struct.get $Object $values i32.const 2 array.get $PropertyValuesArray ref.cast (ref $String) local.set $c
            local.get $a struct.get $String $info i32.const 0x1fffffff i32.and local.set $lo
            local.get $b struct.get $String $info i32.const 0x1fffffff i32.and local.set $ro
            local.get $a struct.get $String $data ref.cast (ref $StringBytes) local.set $left
            local.get $b struct.get $String $data ref.cast (ref $StringBytes) local.set $right
            loop $again {op} global.set $keep
                local.get $n i32.const 1 i32.sub local.tee $n br_if $again end)"#));
    }
    let module = wasmtime::Module::new(f.store.engine(), format!("(module {wat})")).unwrap();
    let instance = wasmtime::Instance::new(&mut f.store, &module, &imports).unwrap();
    measure_phases(&mut f, instance, source, phases.iter().map(|r|r.0));
}
