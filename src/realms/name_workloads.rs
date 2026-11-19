// Linux-only, opt-in measurement of linked page units in a child Browser realm.
use super::PolicyFixture;
use crate::embedding as js;
use std::{fs, io::Read, os::fd::FromRawFd, path::Path, time::Instant};

fn counter() -> fs::File {
    // perf_event_attr v0. Count retired user instructions on this thread only.
    let mut attr = [0u64; 8];
    attr[0] = 64 << 32; // PERF_TYPE_HARDWARE, sizeof(attr)
    attr[1] = 1; // PERF_COUNT_HW_INSTRUCTIONS
    attr[5] = (1 << 5) | (1 << 6); // exclude kernel and hypervisor
    let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 8) };
    assert!(
        fd >= 0,
        "perf_event_open: {}",
        std::io::Error::last_os_error()
    );
    unsafe { fs::File::from_raw_fd(fd as i32) }
}

fn count(file: &mut fs::File) -> u64 {
    let mut bytes = [0; 8];
    file.read_exact(&mut bytes).unwrap();
    u64::from_ne_bytes(bytes)
}

fn thread_ns() -> u64 {
    let mut timestamp = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut timestamp) },
        0
    );
    timestamp.tv_sec as u64 * 1_000_000_000 + timestamp.tv_nsec as u64
}

fn execute(
    f: &mut PolicyFixture,
    source: &str,
    counter: &mut fs::File,
) -> anyhow::Result<(u64, u128, u64)> {
    let unit = js::compile_script_unit(&mut f.store, source)?;
    let module = crate::units::quick_module(crate::units::testing::engine(), &unit.wasm)?;
    let entry = js::link_script_unit(&mut f.store, &unit, &module)?;
    let cpu = thread_ns();
    let before = count(counter);
    let start = Instant::now();
    if let Err(err) = entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]) {
        f.script_error(err, &source[..source.len().min(160)]);
    }
    Ok((
        count(counter) - before,
        start.elapsed().as_nanos(),
        thread_ns() - cpu,
    ))
}

fn page_sources(name: &str) -> Vec<String> {
    if name == "tooling-acorn" {
        let source =
            fs::read_to_string("/data/ferro-agents/shared-bench/wl/tooling-acorn-i1.n.js").unwrap();
        let input = source.find("\nvar __input =").unwrap();
        let app = source.rfind("\nvar __bench =").unwrap();
        let end = source.rfind("\nvar __bench_t1 =").unwrap();
        return vec![
            source[..input].into(),
            source[input..app].into(),
            source[app..end].into(),
            "if(__bench.setup)__bench.setup(); var value=__bench.run();".into(),
        ];
    }
    if name == "handlebars" {
        let all = fs::read_to_string("/data/ferro-agents/shared-bench/handlebars/all.js").unwrap();
        let cut = all.find("// Requires Handlebars").unwrap();
        return vec![all[..cut].to_owned(), all[cut..].to_owned()];
    }
    let network_only = name == "page-network";
    let path = Path::new("bench/workloads").join(if network_only {
        "page-youtube-base"
    } else {
        name
    });
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(path.join("workload.json")).unwrap()).unwrap();
    let mut units = vec![fs::read_to_string("bench/lib/prelude.js").unwrap()];
    for part in manifest["parts"].as_array().unwrap() {
        let file = part.as_str().or_else(|| part["file"].as_str()).unwrap();
        let file = if let Some(file) = file.strip_prefix("@root/") {
            Path::new(file).into()
        } else if let Some(file) = file.strip_prefix("@external/") {
            let file = if network_only && file == "base.js" {
                "network.js"
            } else {
                file
            };
            Path::new(manifest["external_dir"].as_str().unwrap()).join(file)
        } else if let Some(file) = file.strip_prefix("@lib/") {
            Path::new("bench/lib").join(file)
        } else {
            path.join(file)
        };
        let mut text = fs::read_to_string(file).unwrap();
        if let Some(cut) = part.get("cut").and_then(|v| v.as_str()) {
            text.truncate(text.rfind(cut).unwrap());
        }
        units.push(text);
    }
    let asynchronous = manifest["async"] == true;
    let driver = if asynchronous {
        "var value,finished=false; (async function(){if(__bench.setup)await __bench.setup();value=await __bench.run();finished=true})(); __fsDrain(); if(!finished)throw Error('async result')"
    } else {
        "if(__bench.setup)__bench.setup(); var value=__bench.run();"
    };
    units.push(driver.into());
    units
}

// Feed the cost study's actual API response to a later-loaded application.
// Generate the wire bytes outside the measured Store so none of the producer's
// source-level property names can pre-register the consumer's fields.
fn fetched_json_units(f: &mut PolicyFixture, split: bool) -> Vec<String> {
    let source = fs::read_to_string("bench/workloads/app-json/bench.js").unwrap();
    let generator = source.replace(
        "text = JSON.stringify(data);",
        "process.stdout.write(JSON.stringify(data));",
    );
    let json = std::process::Command::new(
        "/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node",
    )
    .args(["-e", &format!("{generator}\n__bench.setup();")])
    .output()
    .unwrap();
    assert!(json.status.success() && !json.stdout.is_empty());
    let payload = f.text(std::str::from_utf8(&json.stdout).unwrap());
    f.expose("pagePayload", payload);

    let start = source.find("    setup: function () {").unwrap();
    let end = source[start..].find("    run: function () {").unwrap() + start;
    let mut consumer = source;
    consumer.replace_range(start..end, "    setup: function () { data=pageData; },\n");
    let producer = "var pageData=JSON.parse(pagePayload);".to_owned();
    let mut units = if split {
        vec![producer, consumer]
    } else {
        vec![consumer, producer]
    };
    units.push("__bench.setup(); var value=__bench.run();".to_owned());
    units
}

fn probe(name: &str, split: bool, perf: &mut fs::File) -> anyhow::Result<()> {
    let mut f = PolicyFixture::new();
    if std::env::var_os("FS_OLD_STORE").is_some() {
        // Use the actual full canonical table, index and arena addresses.
        // All producer frames retire before linking the page being measured.
        // Admit full-length record fields on compact objects in retired
        // documents until the text quota has less than one short field left.
        let fields = "for(var i=0;i<128;i++){var k=('f'+(frameSequence*128+i).toString(36)+'_').padEnd(64,'x');var r={[k]:i};}";
        super::churn_source_frames(&mut f, 64, fields, |_, _| {});
        let units = f
            .runtime
            .get_global(&mut f.store, "global/fs_runtime_name_units")
            .unwrap();
        let used = units.get(&mut f.store).unwrap_i32();
        // Consume the sub-64-unit tail with one additional eligible field.
        if used < 524_288 {
            let left = 524_288 - used;
            assert!(left < 64);
            f.script(&format!("var tailRecord={{['Q'.repeat({left})]:1}}"));
        }
        assert_eq!(units.get(&mut f.store).unwrap_i32(), 524_288);
    }
    let child = f.child();
    let object = f.get(child, "Object");
    f.call("func/fs_realm_enter_probe", &[object]);
    f.call("func/bp_install", &[]);
    f.script("__ferroTTInstall(function(x){return x},function(x){return x});console.log=function(x){globalThis.lastLog=x};globalThis.print=console.log;if(typeof performance==='undefined')globalThis.performance={now:function(){return Date.now()}};");
    for name in ["translations", "hits", "comparisons", "local_maps"] {
        if std::env::var_os("FS_NAME_COUNTERS").is_some() {
            let counter = f
                .runtime
                .get_global(&mut f.store, &format!("global/fs_diag_{name}"))
                .expect("missing instrumented runtime counter");
            counter.set(&mut f.store, wasmtime::Val::I64(0)).unwrap();
        }
    }
    let study = super::admission_study::Study::attach(&mut f);
    let mut totals = (0, 0, 0);
    let mut run = |f: &mut PolicyFixture, text: &str| -> anyhow::Result<(u64, u128, u64)> {
        let r = execute(f, text, perf)?;
        totals.0 += r.0;
        totals.1 += r.1;
        totals.2 += r.2;
        Ok(r)
    };
    let mut first = (0, 0, 0);
    let mut work = (0, 0, 0);
    let mut digest = String::new();
    if name.starts_with("alt") || name == "records" {
        let fields = if name == "records" {
            20
        } else {
            name[3..].parse().unwrap()
        };
        let records = if name == "records" { 100000 } else { 1 };
        let padding = if records == 1 {
            "for(var p=0;p<80;p++)r['pad'+p]=p;"
        } else {
            ""
        };
        let reads = (0..fields)
            .map(|i| format!("+r.pageField{i}"))
            .collect::<String>();
        let iterations = if records == 1 { 200000 } else { 1 };
        let read = format!(
            "function consume(){{var n=0;for(var j=0;j<{iterations};j++)for(var k=0;k<rows.length;k++){{var r=rows[k];n+=0{reads}}}if(n!=={})throw Error('checksum')}}",
            fields * (fields - 1) / 2 * records * iterations
        );
        if !split {
            run(&mut f, &read)?;
        }
        run(
            &mut f,
            &format!(
                "var rows=[];for(var i=0;i<{records};i++){{var r={{}};{padding} for(var j=0;j<{fields};j++)r['pageField'+j]=j;rows.push(r)}}"
            ),
        )?;
        if split {
            run(&mut f, &read)?;
        }
        first = run(&mut f, "consume();")?;
        work = run(&mut f, "consume();")?;
    } else {
        // Each page's workload returns a real digest. Publish its result as a
        // computed-key record, then run the identical literal-name consumer.
        let check = if name == "handlebars" {
            "resultRecord.pageValue"
        } else {
            "__bench.check(resultRecord.pageValue)"
        };
        let consumer = format!(
            "function consumeResult(){{if(resultRecord.pageCount!==1)throw Error('page result');globalThis.digest=String({check})}}"
        );
        if !split {
            run(&mut f, &consumer)?;
        }
        let mut sources = if name == "app-json-fetched" {
            fetched_json_units(&mut f, split)
        } else {
            page_sources(name)
        };
        if name == "handlebars" && split {
            let fixture = sources.last_mut().unwrap();
            let a = fixture.find("const rows = Array.from").unwrap();
            let b = a + fixture[a..].find("}));").unwrap() + 4;
            // Fetched rows are fresh for each render pass. The library and fixture
            // first see the computed id, title and completed fields after linking.
            let data = "var pageRows=[];for(var p=0;p<3;p++){var arr=[];for(var i=0;i<100;i++){var r={};r[['i','d'].join('')]='id-'+i;r[['ti','tle'].join('')]='Todo '+i+' <tag>';r[['com','pleted'].join('')]=false;arr.push(r)}pageRows.push(arr)}";
            fixture.replace_range(a..b, "const rows = pageRows.shift();");
            run(&mut f, data)?;
        }
        if std::env::var_os("FS_CLASSIC_SOURCE").is_some() {
            sources = vec![sources.join("\n;\n")];
        }
        for source in sources {
            work = run(&mut f, &source)?;
        }
        if name == "handlebars" {
            run(&mut f, "var value=JSON.parse(lastLog).checksum;")?;
        }
        run(
            &mut f,
            "var resultRecord={};resultRecord[['page','Value'].join('')]=value;resultRecord[['page','Count'].join('')]=1;",
        )?;
        if split {
            run(&mut f, &consumer)?;
        }
        run(&mut f, "consumeResult();")?;
        let global = f.global();
        let val = f.get(global, "digest");
        let p = f.call("page_alloc", &[wasmtime::Val::I32(8192)])[0];
        let n = f.call("func/br_encode", &[val, p])[0].unwrap_i32() as usize;
        let mem = f.runtime.get_memory(&mut f.store, "memory").unwrap();
        digest = String::from_utf8_lossy(&mem.data(&f.store)[p.unwrap_i32() as usize..][..n])
            .into_owned();
    }
    if let Some(study) = study {
        study.report(name, split);
    }
    let counters = ["translations", "hits", "comparisons", "local_maps"].map(|n| {
        f.runtime
            .get_global(&mut f.store, &format!("global/fs_diag_{n}"))
            .map(|g| g.get(&mut f.store).unwrap_i64())
            .unwrap_or(0)
    });
    let heap = if name == "records" || std::env::var_os("FS_PAGE_HEAP").is_some() {
        f.store.gc(None).unwrap();
        f.store
            .gc_heap_object_statistics()
            .unwrap()
            .iter()
            .map(|r| r.2)
            .sum::<u64>()
    } else {
        0
    };
    let linear = f
        .runtime
        .get_memory(&mut f.store, "memory")
        .unwrap()
        .data_size(&f.store);
    eprintln!(
        "PAGE {}",
        serde_json::json!({"name":name,"split":split,"heap":heap,"linear":linear,"instructions":totals.0,"ns":totals.1 as u64,"cpu_ns":totals.2,"work_cpu_ns":work.2,"first_instructions":first.0,"first_ns":first.1 as u64,"work_instructions":work.0,"work_ns":work.1 as u64,"digest":digest,"counters":counters})
    );
    Ok(())
}

#[test]
#[ignore = "child-realm application instruction and time study"]
fn child_name_workloads() {
    let mut perf = counter();
    let mut names = fs::read_dir("bench/workloads")
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|s| s.starts_with("zoo-") || s.starts_with("app-"))
        .collect::<Vec<_>>();
    names.extend(
        [
            "app-json-fetched",
            "tooling-acorn",
            "handlebars",
            "alt2",
            "alt16",
            "records",
        ]
        .map(String::from),
    );
    if let Ok(cases) = std::env::var("FS_NAME_CASE") {
        for page in ["page-network", "page-youtube-base", "page-youtube-all"] {
            if cases.split(',').any(|case| case == page) {
                names.push(page.into());
            }
        }
    }
    names.sort();
    let mut errors = Vec::new();
    for name in names {
        if std::env::var("FS_NAME_CASE")
            .is_ok_and(|cases| !cases.split(',').any(|case| case == name))
        {
            continue;
        }
        for split in [false, true] {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                probe(&name, split, &mut perf)
            }));
            if !matches!(result, Ok(Ok(()))) {
                eprintln!("PAGE_ERROR {name} {split}: {result:?}");
                errors.push((name.clone(), split));
            }
        }
    }
    assert!(errors.is_empty(), "{errors:?}");
}

// Compare warmed accesses and the first pass through fresh receivers.
// PERF_COUNT_HW_INSTRUCTIONS counts only this page thread, in user space.
#[test]
#[ignore = "page-thread dictionary miss instruction study"]
fn dictionary_miss_instructions() {
    let mut perf = counter();
    for global in [false, true] {
        for locals in [0, 1, 8, 100] {
            let mut f = PolicyFixture::new();
            let target = if global { "globalThis" } else { "{ present: 1 }" };
            f.script(&format!("var dictionary={target}; dictionary.present=1;
                for(let j=0;j<{locals};j++) dictionary['x'.repeat(65)+(j===0?'':j)]=2;
                Object.prototype.inheritedMethod=function(){{return 1}};"));
            for (op, expression) in [
                ("miss", "dictionary.absentField === undefined"),
                ("inherited", "dictionary.inheritedMethod()"),
                ("in", "!('absentField' in dictionary)"),
                ("own", "!dictionary.hasOwnProperty('absentField')"),
                ("hit", "dictionary.present"),
            ] {
                // The function itself follows the selected tier policy. The
                // small native driver calls it after linking and warm-up.
                f.script(&format!("function readField(n){{let sum=0; for(let i=0;i<n;++i) sum+=({expression}); return sum;}}"));
                let unit = js::compile_script_unit(&mut f.store, "if(readField(16384)!==16384)throw Error('sum');").unwrap();
                let module = crate::units::quick_module(crate::units::testing::engine(), &unit.wasm).unwrap();
                let entry = js::link_script_unit(&mut f.store, &unit, &module).unwrap();
                let entries = f.runtime.get_global(&mut f.store, "global/fs_tier0_entries").unwrap();
                let initial = entries.get(&mut f.store).unwrap_i32();
                let mut samples = Vec::new();
                for _ in 0..4 {
                    let before = count(&mut perf);
                    entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap();
                    samples.push(count(&mut perf) - before);
                }
                let interpreted = entries.get(&mut f.store).unwrap_i32() != initial;
                assert_eq!(interpreted, std::env::var("FERROSCRIPT_TIER_THRESHOLD").as_deref() == Ok("inf"));
                samples.remove(0);
                samples.sort_unstable();
                eprintln!("MISS global={global} locals={locals} op={op} instructions={:.2}", samples[1] as f64 / 16384.);
            }
        }
    }
    // One lookup per distinct fresh dictionary. Warm the JS function and
    // site against a separate batch, then revisit the measured receivers.
    for locals in [1, 8, 100] {
        for name in ["absentField", "xbsentField", "xxsentField"] {
            let mut f = PolicyFixture::new();
            f.script(&format!("function makeBatch(n){{let rows=[];for(let i=0;i<n;i++){{let d={{present:1}}; for(let j=0;j<{locals};j++) d['x'.repeat(65)+(j===0?'':j)]=j; rows.push(d)}}return rows}}
                var warmRows=makeBatch(12), freshRows=makeBatch(512);"));
            f.script(&format!("function scanAbsent(rows){{let sum=0;for(let i=0;i<rows.length;i++)sum+=rows[i].{name}===undefined;return sum}}
                if(scanAbsent(warmRows)!==12)throw Error('warm');"));
            let unit = js::compile_script_unit(&mut f.store, "if(scanAbsent(freshRows)!==512)throw Error('scan');").unwrap();
            let module = crate::units::quick_module(crate::units::testing::engine(), &unit.wasm).unwrap();
            let entry = js::link_script_unit(&mut f.store, &unit, &module).unwrap();
            for pass in 1..=2 {
                let before = count(&mut perf);
                entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap();
                eprintln!("FIRST locals={locals} name={name} pass={pass} instructions={:.2}", (count(&mut perf)-before) as f64 / 512.);
            }
        }
    }
}

thread_local! {
    static DEFINE_MARKS: std::cell::RefCell<Option<(fs::File, Vec<(i32,u64)>)>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn trace_define_mark(id: i32) {
    DEFINE_MARKS.with_borrow_mut(|marks| {
        if let Some((perf, events)) = marks {
            let at = count(perf);
            events.push((id, at));
        }
    });
}

fn report_define_marks(name: &str, events: &[(i32, u64)]) { report_marks(name, events, 8192.) }

fn report_marks(name: &str, events: &[(i32, u64)], iterations: f64) {
    let mut totals = std::collections::BTreeMap::new();
    let mut stack = Vec::new();
    for (index, &(id, at)) in events.iter().enumerate() {
        if id > 0 {
            stack.push((id, at, index));
        } else {
            let (before, start, ix) = stack.pop().unwrap();
            assert_eq!(before, -id);
            let entry = totals.entry(before).or_insert((0u64, 0usize, 0usize));
            entry.0 += at - start;
            entry.1 += index - ix;
            entry.2 += 1;
        }
    }
    assert!(stack.is_empty());
    if let Some(&(cycles, _, calls)) = totals.get(&60) {
        let crossing = cycles as f64 / calls as f64;
        for (id, (cycles, markers, calls)) in totals {
            eprintln!(
                "STAGE {name} {id}: {:.1} instructions/op, {:.2} calls/op",
                (cycles as f64 - crossing * markers as f64) / iterations,
                calls as f64 / iterations
            );
        }
    }
}

// Embedders use the main realm as the Browser Store's host and execute a
// document in a child realm. Enter it before preparing or timing the page.
fn wrapper_page() -> PolicyFixture {
    let mut f = PolicyFixture::new();
    let child = f.child();
    let object = f.get(child, "Object");
    f.call("func/fs_realm_enter_probe", &[object]);
    f.call("func/bp_install", &[]);
    f.script("__ferroTTInstall(function(x){return x},function(x){return x});");
    f
}

fn collection_count(f: &PolicyFixture) -> u64 {
    f.store.gc_heap_diagnostics().into_iter()
        .find(|(key, _)| *key == "collections").map_or(0, |(_, n)| n)
}

// The external HTML stays with the embedder. Only its setup and operations
// run here. The host times the original loop in an independently linked unit.
#[test]
#[ignore = "embedder wrapper instruction and retained heap study"]
fn wrapper_define_cost() {
    let mut f = wrapper_page();
    let mut perf = counter();
    let gc = std::env::var_os("FS_WRAPPER_GC").is_some();
    if gc { f.store.enable_gc_diagnostics(); }
    let path =
        std::env::var("FS_WRAPPER_FIXTURE").expect("set FS_WRAPPER_FIXTURE to primitives.html");
    let html = fs::read_to_string(path).unwrap();
    let script = html.split_once("<script>").unwrap().1;
    let census = script.contains("function setupRelation(warm)");
    let source = if census {
        let (setup, tail) = script.split_once("const group = ").unwrap();
        let (_, cases) = tail.split_once(';').unwrap();
        format!("{setup}const group='engine';{}", cases.split_once("let batch = ").unwrap().0)
    } else {
        script.split_once("const result=[];").unwrap().0.to_owned()
    };
    f.script("var HTMLElement=function(){}, Document=function(){}, Node=function(){};");
    let controls = r#"
        add('descriptor literal',null,i=>({value:i}));
        add('pooled descriptor',null,i=>pool._handle);
        const makeValue=i=>({value:i}), descSink=[];
        add('factory only',newObjects,i=>{const o=objects[i];descSink[0]=makeValue(i);return o});
        add('direct fixed',newObjects,i=>Object.defineProperty(objects[i],'_handle',{value:i}));
        add('direct pooled',newObjects,i=>Object.defineProperty(objects[i],'_handle',pool._handle));
        // Same receiver, captured key and factory as the individually timed
        // defines, with the consumer removed. The callback still evaluates
        // all inputs in order and returns the receiver.
        function control(name, makeDescriptor) {
            add('factory and receiver', newObjects, i=>{
                const o=objects[i]; name; makeDescriptor(i); return o
            });
        }
        control('_handle',i=>({value:i}));
        add('read define method',null,i=>Object.defineProperty);
        add('read create method',null,i=>Object.create);
        add('bare factory',null,i=>makeValue(i));
        add('bare descriptor bag',null,i=>descriptors(i));
        add('bare pooled bag',null,i=>pool);
        add('apply pooled bag',null,i=>Object.defineProperties(Object.create(proto),pool));
        add('create pooled bag',null,i=>Object.create(proto,pool));
        var row;
        function runBatch(row){for(let i=0;i<count;i++)sink=row.operation(i)}
        function prepare(){if(row.setup)row.setup()}
    "#;
    let controls = if census { r#"
        var row;
        function prepare(){if(row.prep)row.prep()}
        function runBatch(row){for(let i=0;i<count;++i)sink=row.call(i)}
        add('create public',i=>Object.create(proto));
        add('materialized pool',i=>capturedDefine({},'_handle',bag._handle));
    "# } else { controls };
    let local_driver = !census && std::env::var_os("FS_WRAPPER_LOCAL").is_some();
    // The local comparison executes the row body in the loop with its operands
    // as parameters. Capture the two private factory arguments at registration.
    let source = if local_driver {
        source.replace("function property(label,position,name,makeDescriptor){",
            "function property(label,position,name,makeDescriptor){fixtureInputs[label]=[name,makeDescriptor];")
    } else { source.to_owned() };
    // In the page's next() the selected row is a local and the loop and
    // callbacks belong to the same script. Preserve both for tier analysis.
    f.script(&format!("const fixtureInputs=Object.create(null);\n{source}\n{controls}"));
    if local_driver {
        f.script(r#"
            fixtureInputs['factory and receiver']=['_handle',makeValue];
            var localKernel;
            function selectKernel() {
                const text=Function.prototype.toString.call(row.operation);
                let body;
                if (row.operation===original) {
                    body='const id=i;'+text.slice(text.indexOf('{')+1,text.lastIndexOf('}'));
                } else {
                    const rhs=text.slice(text.indexOf('=>')+2).trim();
                    body=rhs[0]==='{' ? rhs.slice(1,-1) : 'last=('+rhs+')';
                }
                body=body.replace(/\breturn\s+/g,'last=');
                localKernel=Function('count','proto','objects','map','weak','tag','local','ns',
                    'metadata','set','apply','boundWeakSet','pool','name','makeDescriptor','makeValue',
                    'descSink','original','descriptors','let last;for(let i=0;i<count;++i){'+body+'}return last');
            }
            function runLocal() {
                const inputs=fixtureInputs[row.name]||[];
                sink=localKernel(count,proto,objects,map,weak,tag,local,ns,metadata,set,apply,
                    boundWeakSet,pool,inputs[0],inputs[1],makeValue,descSink,original,descriptors);
            }
        "#);
    }
    let compile = |f: &mut PolicyFixture, source: &str| {
        let unit = js::compile_script_unit(&mut f.store, source).unwrap();
        let module =
            crate::units::quick_module(crate::units::testing::engine(), &unit.wasm).unwrap();
        js::link_script_unit(&mut f.store, &unit, &module).unwrap()
    };
    let run = compile(&mut f, if local_driver { "runLocal();" } else { "runBatch(row);" });
    let prep = compile(&mut f, "prepare();");
    let mut names = vec![
        "loop control".into(),
        "prototype control".into(),
        "object access control".into(),
        "Object.create".into(),
    ];
    names.extend(
        [
            "_handle",
            "nodeType",
            "tagName",
            "localName",
            "namespaceURI",
        ]
        .map(|n| format!("define {n}")),
    );
    for pos in [1, 5] {
        for key in ["string", "symbol"] {
            for flags in ["fixed", "configurable", "assignment flags"] {
                names.push(format!("define {pos} {key} {flags}"));
            }
        }
    }
    names.extend(
        [
            "Object.create + five defines",
            "Object.defineProperties",
            "Object.create with descriptors",
            "Object.create with pooled descriptors",
            "literal __proto__",
            "Map.get hit",
            "Map.get miss",
            "Map.set",
            "WeakMap.set direct",
            "WeakMap.set captured",
            "WeakMap.set bound",
            "metadata tuple",
            "Object.create + five defines + Map + WeakMap",
            "descriptor literal",
            "pooled descriptor",
            "factory only",
            "factory and receiver",
            "read define method",
            "read create method",
            "direct fixed",
            "direct pooled",
            "bare factory", "bare descriptor bag", "bare pooled bag", "apply pooled bag", "create pooled bag",
        ]
        .map(String::from),
    );
    if census {
        names = ["loop","receiver control","create public","create captured","create private member","create bound",
            "define captured inline","define captured factory","define private member inline","define private member ordinary",
            "define public ordinary","member prefix 5","ordinary member prefix 5","captured prefix 5","materialized pool","pooled",
            "create apply","define apply inline","define bound inline"].map(str::to_owned).to_vec();
    }
    let entries = f.runtime.get_global(&mut f.store, "global/fs_tier0_entries").unwrap();
    for name in names {
        if std::env::var("FS_WRAPPER_ROW").is_ok_and(|filter| !filter.split('|').any(|s| s == name))
        {
            continue;
        }
        f.script(&format!(
            "row=cases.find(r=>r.name==={}); if(!row)throw Error('case');",
            serde_json::to_string(&name).unwrap()
        ));
        if local_driver { f.script("selectKernel();"); }
        let mut samples = Vec::new();
        for batch in 0..6 {
            prep.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                .unwrap();
            let trace = batch == 1 && std::env::var_os("FS_DEFINE_TRACE").is_some();
            if trace {
                DEFINE_MARKS
                    .with_borrow_mut(|m| *m = Some((counter(), Vec::with_capacity(1 << 20))));
            }
            let collections = if gc { collection_count(&f) } else { 0 };
            let entered = entries.get(&mut f.store).unwrap_i32();
            let begin = count(&mut perf);
            run.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                .unwrap();
            let cost = count(&mut perf) - begin;
            if gc {
                eprintln!("BATCH {name}\t{batch}\t{:.1}\t{}", cost as f64 / 8192., collection_count(&f) - collections);
            }
            if batch == 5 {
                let interpreted = entries.get(&mut f.store).unwrap_i32() - entered;
                eprintln!("TIER {name} entries={interpreted}");
            }
            if trace {
                DEFINE_MARKS.with_borrow_mut(|m| report_define_marks(&name, &m.take().unwrap().1));
            }
            if batch != 0 {
                samples.push(cost)
            }
        }
        samples.sort_unstable();
        eprintln!("WRAPPER {name}\t{:.1}", samples[2] as f64 / 8192.);
    }
    if census {
        f.script("const original=cases.find(r=>r.name==='member prefix 5').call,tag='B',local='b';");
    }
    for (name, make) in [
        ("wrapper", "original(1)"),
        (
            "literal",
            "({__proto__:proto,_handle:1,nodeType:1,tagName:tag,localName:local,namespaceURI:ns})",
        ),
    ] {
        f.script(&format!("var retained=Array(10000).fill(null); function fillRetained(){{for(let i=0;i<10000;i++)retained[i]={make};}};fillRetained();retained.fill(null);"));
        let fill = compile(&mut f, "fillRetained();");
        let live = |f: &mut PolicyFixture| {
            f.store.gc(None).unwrap();
            f.store
                .gc_heap_object_statistics()
                .unwrap()
                .iter()
                .map(|s| s.2)
                .sum::<u64>()
        };
        let before = live(&mut f);
        fill.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
            .unwrap();
        eprintln!(
            "RETAIN {name} {:.2}",
            (live(&mut f) as i64 - before as i64) as f64 / 10000.
        );
        let global = f.global();
        let array = f
            .get(global, "retained")
            .unwrap_anyref()
            .unwrap()
            .as_struct(&f.store)
            .unwrap()
            .unwrap();
        let cells = array
            .field(&mut f.store, 0)
            .unwrap()
            .unwrap_anyref()
            .unwrap()
            .as_array(&f.store)
            .unwrap()
            .unwrap();
        let mut scope = wasmtime::RootScope::new(&mut f.store);
        let mut first = None;
        for i in 0..10000 {
            let row = cells
                .get(&mut scope, i)
                .unwrap()
                .unwrap_anyref()
                .unwrap()
                .as_struct(&scope)
                .unwrap()
                .unwrap();
            let shape = *row.field(&mut scope, 5).unwrap().unwrap_anyref().unwrap();
            if let Some(expected) = first {
                assert!(wasmtime::Rooted::ref_eq(&scope, &expected, &shape).unwrap());
            } else {
                first = Some(shape);
            }
        }
        eprintln!("LAYOUT {name} 10000 objects, one shape");
    }
}

// Isolate each operation from resolving the page fixture's captures, fetching
// its callback and invoking its descriptor factory. Fresh receivers are
// prepared outside the counter. All kernels return their last result.
#[test]
#[ignore = "wrapper operations with local operands"]
fn wrapper_inner_cost() {
    let mut f = wrapper_page();
    let mut perf = counter();
    let gc = std::env::var_os("FS_WRAPPER_GC").is_some();
    if gc { f.store.enable_gc_diagnostics(); }
    f.script(
        "var p={}, rows, last; const topRows=Array.from({length:8192},()=>({})); function capture(reader){const captured=topRows;return reader(captured)} function prepareRows(){rows=Array.from({length:8192},()=>({}))}",
    );
    f.script("let globalRows=topRows, globalSink; function identity(x){return x}");
    for (name, body) in [
        ("loop", "last=p;"),
        ("receiver", "last=rows[i];"),
        ("local", "last=localRows[i];"),
        ("captured", "last=captured[i];"),
        ("topConst", "last=topRows[i];"),
        ("topLet", "last=globalRows[i];"),
        ("topOnly", "last=topRows;"),
        ("capturedOnly", "last=captured;"),
        ("paramOnly", "last=rows;"),
        ("globalSink", "globalSink=p;"),
        ("callback", "last=identity(i);"),
        ("emptyObject", "last={};"),
        ("literalProto", "last={__proto__:p};"),
        ("create", "last=Object.create(p);"),
        (
            "define",
            "last=Object.defineProperty(rows[i],'k',{value:i});",
        ),
        (
            "five",
            "const o=Object.create(p); Object.defineProperty(o,'a',{value:i}); Object.defineProperty(o,'b',{value:1,configurable:true}); Object.defineProperty(o,'c',{value:2,configurable:true}); Object.defineProperty(o,'d',{value:3,configurable:true}); Object.defineProperty(o,'e',{value:4,configurable:true}); last=o;",
        ),
        ("literal", "last={__proto__:p,a:i,b:1,c:2,d:3,e:4};"),
    ] {
        let kernel = format!("function kernel(p,rows,n){{let last;const localRows=rows;for(let i=0;i<n;++i){{{body}}}return last}}");
        if name.starts_with("captured") {
            f.script(&format!("var kernel=capture(captured=>({kernel}));"));
        } else { f.script(&kernel); }
        let unit = js::compile_script_unit(&mut f.store, "last=kernel(p,rows,8192);").unwrap();
        let module =
            crate::units::quick_module(crate::units::testing::engine(), &unit.wasm).unwrap();
        let entry = js::link_script_unit(&mut f.store, &unit, &module).unwrap();
        let mut samples = Vec::new();
        for batch in 0..6 {
            f.script("prepareRows();");
            let collections = if gc { collection_count(&f) } else { 0 };
            let before = count(&mut perf);
            entry
                .call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                .unwrap();
            let cost = count(&mut perf) - before;
            if gc {
                eprintln!("BATCH {name}\t{batch}\t{:.1}\t{}", cost as f64 / 8192., collection_count(&f) - collections);
            }
            if batch != 0 {
                samples.push(cost);
            }
        }
        samples.sort_unstable();
        eprintln!("INNER {name} {:.1}", samples[2] as f64 / 8192.);
    }
}

#[test]
#[ignore = "Object.defineProperty argument vector and call protocol"]
fn wrapper_dispatch_cost() {
    assert!(std::env::var_os("FS_DEFINE_PARTS").is_some());
    let mut f = wrapper_page();
    let global = f.global();
    let object = f.get(global, "Object");
    let key = f.text("someKey");
    // A primitive receiver would throw in every real builtin below. Any
    // missed diagnostic return makes the probe fail immediately.
    f.script("var probeDesc={value:1};");
    let mut perf = counter();
    for (method, arity) in [
        ("defineProperty", 3),
        ("create", 1),
        ("create", 2),
        ("defineProperties", 2),
    ] {
        let callee = f.get(object, method);
        let args = [
            callee,
            object,
            key,
            key,
            f.get(global, "probeDesc"),
            wasmtime::Val::I32(8192),
        ];
        for label in [
            "control", "return", "vector", "direct", "dispatch", "packed", "scalar",
        ] {
            let name = format!("fs_wrapper_probe_{method}_{arity}_{label}");
            let mut samples = Vec::new();
            for batch in 0..6 {
                let begin = count(&mut perf);
                f.call(&name, &args);
                let total = count(&mut perf) - begin;
                if batch != 0 {
                    samples.push(total);
                }
            }
            samples.sort_unstable();
            eprintln!(
                "PART {method} {arity} {label} {:.1}",
                samples[2] as f64 / 8192.
            );
        }
    }
}

// Keep the query operands and callback boundary identical across rows. Set
// FS_OWN_TRACE for call-boundary PMU markers in a separate diagnostic build.
#[test]
#[ignore = "child-realm own-property query instruction and retention study"]
fn own_query_cost() {
    let mut f = wrapper_page();
    let mut perf = counter();
    let trace = std::env::var_os("FS_OWN_TRACE").is_some();
    let n = if trace { 256 } else { 8192 };
    let mut source = String::from(r#"
        const ap=Array.prototype, readDescriptor=Object.getOwnPropertyDescriptor,
            expected=ap.indexOf, hasOwn=Object.hasOwn, has=Object.prototype.hasOwnProperty;
        const compact={a:0,k:7}, dict={a:0,k:7}, array=[7];
        dict['x'.repeat(65)]=1;
        function callable(){}
        const cases=[], objects=[compact,dict,array,ap,callable];
        let sink, row, subject, key;
        function batch(fn,o,k,n){for(let i=0;i<n;++i)sink=fn(o,k)}
        function check(){const d=readDescriptor(ap,'indexOf');return d!==undefined && hasOwn(d,'value') && d.value===expected}
    "#);
    let mut rows = Vec::new();
    for (kind, hit, miss) in [
        ("compact", "k","absent"), ("dict","k","absent"), ("array","0","5"),
        ("prototype","indexOf","absent"), ("function","name","absent"),
    ] {
        for (outcome, key) in [("hit",hit),("miss",miss)] {
            for (form, operand) in [("constant",format!("'{key}'")),("variable","k".to_string())] {
                for (op, expression) in [
                    ("control", "return true"),
                    ("static", "return Object.hasOwn(o,KEY)"),
                    ("method", "return o.hasOwnProperty(KEY)"),
                    ("call", "return Object.prototype.hasOwnProperty.call(o,KEY)"),
                    ("capturedCall", "return has.call(o,KEY)"),
                    ("in", "return KEY in o"),
                    ("enum", "return o.propertyIsEnumerable(KEY)"),
                    ("descriptor", "return readDescriptor(o,KEY)"),
                    ("value", "const d=readDescriptor(o,KEY);return d===undefined?undefined:d.value"),
                    ("get", "const d=readDescriptor(o,KEY);return d===undefined?undefined:d.get"),
                ] {
                    source.push_str(&format!("cases.push(function(o,k){{{}}});\n",expression.replace("KEY",&operand)));
                    rows.push((kind,key,format!("{kind}/{outcome}/{form}/{op}")));
                }
            }
        }
    }
    for (op,body) in [("control","function(){return true}"),("descriptor","function(){return readDescriptor(ap,'indexOf')}"),("check","check")] {
        source.push_str(&format!("cases.push({body});\n"));
        rows.push(("prototype","indexOf",format!("embedder/{op}")));
    }
    source.push_str(&format!("function runPage(){{for(let i=0;i<{n};++i)sink=row()}}"));
    f.script(&source);
    let compile = |f: &mut PolicyFixture, text: &str| {
        let unit = js::compile_script_unit(&mut f.store,text).unwrap();
        let module = crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
        js::link_script_unit(&mut f.store,&unit,&module).unwrap()
    };
    let run = compile(&mut f,&format!("batch(row,subject,key,{n});"));
    let page = compile(&mut f,"runPage();");
    for (i,(kind,key,label)) in rows.into_iter().enumerate() {
        if trace && !label.contains("/constant/") && !label.starts_with("embedder") { continue }
        let index = ["compact","dict","array","prototype","function"].iter().position(|o| *o==kind).unwrap();
        f.script(&format!("row=cases[{i}];subject=objects[{index}];key=['{key}',''].join('');"));
        let entry = if label.starts_with("embedder") { &page } else { &run };
        let mut samples = Vec::new();
        for pass in 0..if trace {2} else {4} {
            if trace && pass==1 { DEFINE_MARKS.with_borrow_mut(|m| *m=Some((counter(),Vec::with_capacity(1<<16)))); }
            let before=count(&mut perf);
            entry.call(&mut f.store,&[],&mut [wasmtime::Val::null_any_ref()]).unwrap();
            if pass!=0 { samples.push((count(&mut perf)-before) as f64/n as f64); }
            if trace && pass==1 { DEFINE_MARKS.with_borrow_mut(|m| report_marks(&label,&m.take().unwrap().1,n as f64)); }
        }
        samples.sort_by(f64::total_cmp);
        eprintln!("OWN {label} {:.1}", samples[samples.len()/2]);
    }
    let live=|f:&mut PolicyFixture| {
        f.store.gc(None).unwrap();
        f.store.gc_heap_object_statistics().unwrap().into_iter().map(|r|r.2).sum::<u64>()
    };
    f.script("const accessor={get k(){return 1}}, retained=Array(10000).fill(null); function fill(o){for(let i=0;i<10000;++i)retained[i]=readDescriptor(o,'k')}");
    for (kind,o) in [("data","compact"),("accessor","accessor")] {
        f.script(&format!("fill({o});retained.fill(null);"));
        let fill=compile(&mut f,&format!("fill({o})"));
        let before=live(&mut f);
        fill.call(&mut f.store,&[],&mut [wasmtime::Val::null_any_ref()]).unwrap();
        eprintln!("OWN_HEAP {kind} {:.2}",(live(&mut f)-before) as f64/10000.);
    }
}

// Isolate page-thread work: prepare the keys outside the counter, and link
// the measured call once. Both tiers run identical code in a Browser child.
#[test]
#[ignore = "linked Browser brand and method instruction measurements"]
fn brand_call_costs() {
    let mut f = PolicyFixture::new();
    let promoted = std::env::var("FERROSCRIPT_TIER_THRESHOLD").as_deref() == Ok("2");
    if promoted {
        crate::dynamic::enable_background_tier_up_workers(&mut f.store, 64, 1, true, crate::units::script_module).unwrap();
    }
    let realm = f.child();
    let object = f.get(realm, "Object");
    f.call("func/fs_realm_enter_probe", &[object]);
    f.call("func/bp_install", &[]);
    let tests = [
        ("control", "i"),
        ("public", "sample._handle"),
        ("symbol", "symObject[sym]"),
        ("object-index", "objects[i]"),
        ("map-method", "map.get"),
        ("map-hit", "map.get(i)"),
        ("map-miss", "misses.get(i)"),
        ("map-has-miss", "misses.has(i)"),
        ("map-has", "map.has(i)"),
        ("map-object", "om.get(sample)"),
        ("map-insert", "fresh.set(i,objects[i])"),
        ("map-update", "map.set(i,sample)"),
        ("weak-insert", "freshWeak.set(objects[i],metadata)"),
        ("weak-update", "weak.set(sample,metadata)"),
        ("weak-get-miss", "weak.get(noEntry)"),
        ("weak-has-miss", "weak.has(noEntry)"),
        ("weak-own-get", "weak.get(sample)"),
        ("weak-own-has", "weak.has(sample)"),
        ("apply-get", "apply(get,weak,[sample])"),
        ("apply-has", "apply(has,weak,[sample])"),
        ("bound-insert", "bound(objects[i],metadata)"),
        ("apply-insert", "apply(set,freshWeak,[objects[i],metadata])"),
        ("bound-update", "boundLive(sample,metadata)"),
        ("apply-update", "apply(set,weak,[sample,metadata])"),
        ("private-in", "Brand.has(priv)"),
        ("private-get", "Brand.get(priv)"),
        ("public-static", "Brand.publicGet(priv)"),
        ("symbol-string-control", "symObject.fixed"),
        ("key-only", "sample"),
        ("symbol-only", "sym"),
        ("array-two", "[sample,metadata]"),
        ("call-update", "set.call(weak,sample,metadata)"),
        ("function-apply", "set.apply(weak,[sample,metadata])"),
        ("reflect-named", "Reflect.apply(set,weak,[sample,metadata])"),
        ("js-direct", "second(sample,metadata)"),
        ("js-bound", "boundSecond(sample,metadata)"),
        ("js-call", "second.call(weak,sample,metadata)"),
        ("js-reflect", "Reflect.apply(second,weak,[sample,metadata])"),
        ("js-apply", "second.apply(weak,[sample,metadata])"),
        ("symbol-later", "manySymbols[sym]"),
    ];
    let functions = tests
        .iter()
        .map(|(_, body)| format!("i=>{body}"))
        .collect::<Vec<_>>()
        .join(",");
    let source = format!(r#"
        var bench=(function(){{
            const n=8192, proto={{}}, sample=Object.create(proto), sym=Symbol("id"),
                symObject={{[sym]:42,fixed:42}}, map=new Map(), misses=new Map(), noEntry={{}}, om=new Map(), weak=new WeakMap(),
                get=WeakMap.prototype.get,has=WeakMap.prototype.has,set=WeakMap.prototype.set,
                apply=Reflect.apply, metadata=[1,"LI","html",false,false,7,0],
                boundLive=set.bind(weak), second=(x,y)=>y, boundSecond=second.bind(weak);
            const manySymbols = {{}};
            for (let j=0;j<7;j++) manySymbols[Symbol()] = j;
            manySymbols[sym] = 42;
            Object.defineProperty(sample,"_handle",{{value:42}});
            for (const [name,value] of [["nodeType",1],["tagName","LI"],["localName","li"],["namespaceURI","http://www.w3.org/1999/xhtml"]])
                Object.defineProperty(sample,name,{{value,configurable:true}});
            Object.defineProperty(weak,"get",{{value:get}});
            Object.defineProperty(weak,"has",{{value:has}});
            class Brand {{ #handle=42; publicHandle=42;
                static has(o){{return #handle in o}} static get(o){{return o.#handle}}
                static publicGet(o){{return o.publicHandle}}
            }}
            const priv=new Brand(); weak.set(sample,42); om.set(sample,42);
            for(let i=0;i<n;i++){{ map.set(i,sample); misses.set(-i-1,sample); }}
            let fresh,freshWeak,bound,objects,op,sink;
            const ops=[{functions}];
            return {{ prep(k){{ op=ops[k]; weak.set(sample,42); fresh=new Map(); freshWeak=new WeakMap(); bound=set.bind(freshWeak);
                objects=[]; for(let i=0;i<n;i++)objects.push(Object.create(proto)); }},
                run(){{for(let i=0;i<n;i++)sink=op(i);return sink}} }};
        }})();
    "#);
    measure_linked_reads(&mut f, &source, &tests, promoted, "brand-calls");
}

fn measure_linked_reads(
    f: &mut PolicyFixture,
    source: &str,
    tests: &[(&str, &str)],
    promoted: bool,
    label: &str,
) {
    let full = std::env::var_os("FERROSCRIPT_BRAND_RELEASE").is_some();
    if full && std::env::var_os("FERROSCRIPT_TIER_THRESHOLD").is_none() {
        let unit = js::compile_script_unit(&mut f.store, source).unwrap();
        let module = crate::units::script_module(f.store.engine(), &unit.wasm, true).unwrap();
        let entry = js::link_script_unit(&mut f.store, &unit, &module).unwrap();
        entry
            .call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
            .unwrap();
    } else {
        f.script(source);
    }
    let unit = js::compile_script_unit(&mut f.store, "bench.run();void 0;").unwrap();
    let module = crate::units::script_module(f.store.engine(), &unit.wasm, full).unwrap();
    let entry = js::link_script_unit(&mut f.store, &unit, &module).unwrap();
    let mut perf = counter();
    for (i, (name, _)) in tests.iter().enumerate() {
        let mut samples = Vec::new();
        let warmups = if promoted { 2 } else { 1 };
        for rep in 0..warmups + 3 {
            f.script(&format!("bench.prep({i});"));
            f.store.gc(None).unwrap();
            let before = count(&mut perf);
            entry
                .call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                .unwrap();
            let instructions = count(&mut perf) - before;
            if promoted {
                crate::dynamic::finish_tier_up(&mut f.store).unwrap();
            }
            if rep >= warmups {
                samples.push(instructions / 8192);
            }
        }
        samples.sort_unstable();
        eprintln!("{label} {name} {}", samples[1]);
    }
    if promoted {
        let installed = crate::dynamic::take_tier_up_totals(&mut f.store).installations;
        eprintln!("installed {installed} background promotions");
        assert!(installed > 0);
    }
}

// The paired reads use the same receiver variable, callback and driver. The
// value in each own/holder slot is the same callable. Keep host setup, sink
// validation and all prototype changes outside the instruction interval.
#[test]
#[ignore = "linked Browser own and inherited read instruction measurements"]
fn method_read_costs() {
    let mut f = PolicyFixture::new();
    let child = f.child();
    let object = f.get(child, "Object");
    f.call("func/fs_realm_enter_probe", &[object]);
    f.call("func/bp_install", &[]);
    let cases = [
        ("control", "r"),
        ("plain-call", "known()"),
        ("map-own", "r.ownMethod"),
        ("map-read", "r.get"),
        ("map-call", "r.get(0)"),
        ("array-own", "r.ownMethod"),
        ("array-read", "r.at"),
        ("array-call", "r.at(0)"),
        ("string-length", "r.length"),
        ("string-read", "r.charAt"),
        ("string-call", "r.charAt(0)"),
        ("class-own", "r.ownMethod"),
        ("class-read", "r.classMethod"),
        ("class-call", "r.classMethod()"),
        ("subclass-own", "r.ownMethod"),
        ("subclass-read", "r.classMethod"),
        ("subclass-call", "r.classMethod()"),
        ("assigned-own", "r.ownMethod"),
        ("assigned-read", "r.assigned"),
        ("assigned-call", "r.assigned()"),
        ("dict-own", "r.ownMethod"),
        ("dict-read", "r.assigned"),
        ("dict-call", "r.assigned()"),
        ("class-call-own", "r.ownMethod()"),
        ("subclass-call-own", "r.ownMethod()"),
        ("assigned-call-own", "r.ownMethod()"),
        ("dict-call-own", "r.ownMethod()"),
    ];
    let operations = cases
        .iter()
        .map(|(_, expr)| format!("r=>{expr}"))
        .collect::<Vec<_>>()
        .join(",");
    let receivers = cases
        .iter()
        .map(|(label, _)| match *label {
            "map-own" => "ownMap",
            "array-own" => "ownArray",
            name => name.split('-').next().unwrap(),
        })
        .collect::<Vec<_>>();
    let receivers = serde_json::to_string(&receivers).unwrap();
    let source = format!(
        r#"
        var bench=(function(){{
          function known(){{return 17}}
          class Parent {{ classMethod(){{return 17}} }}
          class Child extends Parent {{}}
          const proto={{}}; proto.assigned=function assigned(){{return 17}};
          const m=new Map([[0,17]]), arr=[17];
          const inputs={{control:17,plain:17,map:m,array:arr,string:'s',class:new Parent(),
                         subclass:new Child(),assigned:Object.create(proto),dict:Object.create(proto)}};
          for(let i=0;i<90;i++)inputs.dict['k'+i]=i;
          inputs.class.ownMethod=inputs.subclass.ownMethod=Parent.prototype.classMethod;
          inputs.assigned.ownMethod=inputs.dict.ownMethod=proto.assigned;
          m.ownMethod=Map.prototype.get;
          arr.ownMethod=Array.prototype.at;
          // Reads of inherited built-ins see their normal receiver layout.
          // The own Array case needs a materialized own map, so use a twin.
          inputs.ownArray=arr; inputs.ownMap=m;
          inputs.array=[17]; inputs.map=new Map([[0,17]]);
          let op,receiver,sink;
          const ops=[{operations}], names={receivers};
          return {{prep(k){{op=ops[k];receiver=inputs[names[k]]}},
            run(){{for(let i=0;i<8192;i++)sink=op(receiver);return sink}}
          }};
        }})();
    "#
    );
    measure_linked_reads(&mut f, &source, &cases, false, "method-read");
}

// Time the actual shared-runtime exports with stable operands. Import them
// into a Wasm loop with the runtime's canonical recursive types. A single
// host call surrounds 32K operations, including any allocation or collection.
#[test]
#[ignore = "intervals within the collection and receiver-brand operations"]
fn brand_call_components() {
    measured_components(false);
}

#[test]
#[ignore = "method lookup components and installed site records"]
fn method_read_components() {
    measured_components(true);
}

fn measured_components(methods: bool) {
    use wasm_encoder::{
        CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection, ImportSection,
        Instruction as I, Module, RawSection, ValType,
    };
    use wasmparser::{Parser, Payload, TypeRef};
    use wasmtime::Val;
    let rt = crate::units::runtime(crate::units::Variant::Browser, Default::default()).unwrap();
    let mut functions = Vec::new();
    let mut names = std::collections::HashMap::new();
    let mut types = None;
    for payload in Parser::new(0).parse_all(&rt.wasm) {
        match payload.unwrap() {
            Payload::TypeSection(section) => {
                let r = section.range();
                types = Some(&rt.wasm[r.start as usize..r.end as usize]);
            }
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    if let TypeRef::Func(ty) = import.unwrap().ty {
                        functions.push(ty);
                    }
                }
            }
            Payload::FunctionSection(section) => {
                for ty in section {
                    functions.push(ty.unwrap());
                }
            }
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export.unwrap();
                    if export.kind == wasmparser::ExternalKind::Func {
                        names.insert(export.name, functions[export.index as usize]);
                    }
                }
            }
            _ => {}
        }
    }
    let mut f = PolicyFixture::new();
    let parent = f.global();
    f.script(r#"
        var o = {}, symbol = Symbol(), m = new Map(), w = new WeakMap(), values = [o, 42];
        o[symbol] = 42;
        m.set(o, 42);
        w.set(o, 42);
        var numeric = new Map(), index = 321, absent = -1, plain = {};
        for (let j = 0; j < 8192; j++) numeric.set(j, o);
        w.set(plain, 42);
        var boundGet = w.get.bind(w), boundKey = w.get.bind(w, plain);
        class C { #x = 1; get() { return this.#x; } }
        var priv = new C();
    "#);
    let key = f.get(parent, "o");
    let m = f.get(parent, "m");
    let w = f.get(parent, "w");
    let symbol = f.get(parent, "symbol");
    let array = f.get(parent, "values");
    let priv_obj = f.get(parent, "priv");
    let fn_scope = f
        .get(priv_obj, "get")
        .unwrap_anyref()
        .unwrap()
        .as_struct(&f.store)
        .unwrap()
        .unwrap()
        .field(&mut f.store, 0)
        .unwrap();
    let env = f.call("func/fs_private_environment_at", &[fn_scope, Val::I32(0)])[0];
    let table = f.call("func/fs_collection_receiver", &[m, Val::I32(0)])[0];
    let owner = f.call("func/fs_weak_receiver", &[w, Val::I32(3)])[0];
    let weak_table = f.call("func/fs_weak_table_of", &[key])[0];
    let hash = f.call("func/fs_collection_hash", &[key])[0];
    let get = f.get(w, "get");
    let args = f.call("func/create_arguments_1", &[key])[0];
    let empty = f.call("func/create_arguments_0", &[])[0];
    let numeric = f.get(parent, "numeric");
    let index = f.get(parent, "index");
    let absent = f.get(parent, "absent");
    let plain = f.get(parent, "plain");
    let bound = f.get(parent, "boundGet");
    let bound_key = f.get(parent, "boundKey");
    let map_get = f.get(numeric, "get");
    let numeric_table = f.call("func/fs_collection_receiver", &[numeric, Val::I32(0)])[0];
    let hit_hash = f.call("func/fs_collection_hash", &[index])[0];
    let miss_hash = f.call("func/fs_collection_hash", &[absent])[0];
    let text = f.text("get");
    let name = f.call("func/fs_string_key_offset", &[text])[0];
    assert!(name.unwrap_i32() > 0);
    let site = f.call("page_alloc", &[Val::I32(128)])[0];
    let nil = Val::null_any_ref();
    let i = Val::I32;
    let rows: &[(&str, &[Val])] = &[
        ("fs_read_method_at", &[w, name, site]),
        ("first_argument_or_null/identity-control", &[args]),
        ("first_argument_or_null", &[args]),
        ("fs_collection_hash/number", &[index]),
        ("fs_collection_find/number-hit", &[numeric_table, index, hit_hash]),
        ("fs_collection_find/number-miss", &[numeric_table, absent, miss_hash]),
        ("fs_intrinsic_get_1/number", &[map_get, numeric, index]),
        ("fs_weak_table_of/plain", &[plain]),
        ("fs_intrinsic_get_1/plain", &[get, w, plain]),
        ("fs_weak_holdable", &[plain]),
        ("fs_weak_bind", &[owner]),
        ("fs_weak_table_for", &[plain]),
        ("call_function/bound-no-prefix", &[bound, nil, args, nil]),
        ("call_function/bound-prefix", &[bound_key, nil, empty, nil]),
        ("fs_collection_receiver", &[m, i(0)]),
        ("fs_collection_hash", &[key]),
        ("fs_collection_find", &[table, key, hash]),
        ("fs_weak_receiver", &[w, i(3)]),
        ("fs_weak_table_of", &[key]),
        ("fs_weak_find", &[weak_table, owner]),
        ("fs_weak_lookup", &[owner, key, nil]),
        ("fs_weak_put", &[weak_table, owner, key]),
        ("create_arguments_1", &[key]),
        ("create_arguments_2", &[key, key]),
        ("call_function", &[get, w, args, nil]),
        ("fs_intrinsic_get_1", &[get, w, key]),
        ("fs_apply_get_index", &[array, i(0)]),
        ("fs_create_list_from_array_like", &[array]),
        ("fs_private_environment_at", &[fn_scope, i(0)]),
        ("fs_private_brand", &[priv_obj, env, i(0)]),
        ("fs_private_field_in", &[priv_obj, env, i(0)]),
        ("fs_get_private_field", &[priv_obj, env, i(0)]),
        ("propertymap_get_sym", &[key, symbol]),
        ("get_property_or_array_value", &[key, symbol]),
    ];
    let mut intervals: Vec<(String, Vec<Val>)> = Vec::new();
    if methods {
        f.script(
            r#"
            class ReadParent { classMethod() {return 17} }
            class ReadChild extends ReadParent {}
            var cr = new ReadParent(), sr = new ReadChild(), ar = [17], str = 's';
            var assignedProto = {assigned(){return 17}};
            var assigned = Object.create(assignedProto), dict = Object.create(assignedProto);
            for (let j=0;j<90;j++) dict['k'+j]=j;
            cr.ownMethod = sr.ownMethod = ReadParent.prototype.classMethod;
            assigned.ownMethod = dict.ownMethod = assignedProto.assigned;
        "#,
        );
        let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
        // page_alloc returns a reusable inbound buffer. The fixture's name
        // conversions use its beginning. Give each site its own aligned
        // cell in the reserved tail for the entire measurement.
        let mut next_cell = f.call("page_alloc", &[i(4096)])[0].unwrap_i32() + 2048;
        for (receiver, prop, depth) in [
            ("m", "get", 1),
            ("ar", "at", 1),
            ("str", "charAt", 1),
            ("cr", "ownMethod", 0),
            ("cr", "classMethod", 1),
            ("sr", "classMethod", 2),
            ("assigned", "assigned", 1),
            ("dict", "assigned", 1),
        ] {
            let object = f.get(parent, receiver);
            let text = f.text(prop);
            let key = f.call("func/fs_string_key_offset", &[text])[0];
            assert!(key.unwrap_i32() > 0, "unregistered property name {prop}");
            let mut holder = object;
            for _ in 0..depth {
                holder = f.call("func/get_own_prototype", &[holder])[0];
            }
            if receiver != "str" && receiver != "ar" {
                let map = object
                    .unwrap_anyref()
                    .unwrap()
                    .as_struct(&f.store)
                    .unwrap()
                    .unwrap();
                let compact = map
                    .field(&mut f.store, 5)
                    .unwrap()
                    .unwrap_anyref()
                    .is_some();
                let size = map.field(&mut f.store, 2).unwrap().unwrap_i32();
                let lookup = if compact {
                    "fs_compact_slot"
                } else {
                    "fs_dictionary_index"
                };
                eprintln!("method-receiver {receiver}.{prop} keys={size} compact={compact}");
                intervals.push((format!("{lookup}/{receiver}.{prop}"), vec![object, key]));
            }
            let callable = f.get(object, prop);
            let function = callable
                .unwrap_anyref()
                .unwrap()
                .as_struct(&f.store)
                .unwrap()
                .unwrap();
            let code = function.field(&mut f.store, 1).unwrap();
            let args = vec![callable, code];
            let accepted = f.call("func/fs_direct_target", &args)[0]
                .unwrap_anyref()
                .is_some();
            intervals.push((
                format!("fs_direct_target/{receiver}.{prop}/accepted={accepted}"),
                args,
            ));
            if depth != 0 {
                // All holders here are Objects, which embed PropertyMap.
                let map = holder
                    .unwrap_anyref()
                    .unwrap()
                    .as_struct(&f.store)
                    .unwrap()
                    .unwrap();
                let size = map.field(&mut f.store, 2).unwrap().unwrap_i32();
                let compact = map.field(&mut f.store, 5).unwrap().unwrap_anyref().is_some();
                let values = map
                    .field(&mut f.store, 6)
                    .unwrap()
                    .unwrap_anyref()
                    .unwrap()
                    .as_array(&f.store)
                    .unwrap()
                    .unwrap();
                eprintln!(
                    "method-holder {receiver}.{prop} keys={size} compact={} backing={}",
                    compact,
                    values.len(&f.store).unwrap()
                );
            }
            for entry in ["fs_read_named_property_at", "fs_read_method_at"] {
                let cell = i(next_cell);
                next_cell += crate::lookups::SITE_BYTES as i32;
                memory
                    .write(&mut f.store, cell.unwrap_i32() as usize, &[0; 32])
                    .unwrap();
                f.call(&format!("func/{entry}"), &[object, key, cell]);
                f.call(&format!("func/{entry}"), &[object, key, cell]);
                let mut bytes = [0; 32];
                memory
                    .read(&f.store, cell.unwrap_i32() as usize, &mut bytes)
                    .unwrap();
                let words = bytes
                    .chunks_exact(4)
                    .map(|w| i32::from_le_bytes(w.try_into().unwrap()))
                    .collect::<Vec<_>>();
                eprintln!("method-cell {receiver}.{prop} {entry} {words:?}");
                intervals.push((
                    format!("{entry}/{receiver}.{prop}"),
                    vec![object, key, cell],
                ));
                if entry == "fs_read_method_at" && depth != 0 {
                    // fs_read_holder_at consumes the already-resolved holder
                    // and the slot at cell + 4, including its descriptor check.
                    intervals.push((
                        format!("fs_read_holder_at/{receiver}.{prop}"),
                        vec![holder, key, cell],
                    ));
                    intervals.push((format!("get_own_prototype/{receiver}.{prop}"), vec![object]));
                }
            }
        }
    } else {
        intervals.extend(
            rows.iter()
                .map(|(name, args)| (name.to_string(), args.to_vec())),
        );
    }
    let mut perf = counter();
    for (name, args) in &intervals {
        let operation = name.split('/').next().unwrap();
        let export = format!("func/{operation}");
        let ty = names[export.as_str()];
        // Measure the same cross-instance call and loop with a callee
        // that only returns its reference argument.
        let function = if name.ends_with("/identity-control") {
            let mut module = Module::new();
            module.section(&RawSection { id: 1, data: types.unwrap() });
            let mut functions = FunctionSection::new();
            functions.function(ty);
            module.section(&functions);
            let mut exports = ExportSection::new();
            exports.export("identity", ExportKind::Func, 0);
            module.section(&exports);
            let mut code = CodeSection::new();
            let mut body = Function::new([]);
            body.instruction(&I::LocalGet(0));
            body.instruction(&I::End);
            code.function(&body);
            module.section(&code);
            let module = wasmtime::Module::new(f.store.engine(), module.finish()).unwrap();
            let instance = wasmtime::Instance::new(&mut f.store, &module, &[]).unwrap();
            instance.get_func(&mut f.store, "identity").unwrap()
        } else {
            f.runtime.get_func(&mut f.store, &export).unwrap()
        };
        let results = function.ty(&f.store).results().len();
        let mut module = Module::new();
        module.section(&RawSection {
            id: 1,
            data: types.unwrap(),
        });
        let mut imports = ImportSection::new();
        imports.import("r", "op", EntityType::Function(ty));
        module.section(&imports);
        let mut functions = FunctionSection::new();
        functions.function(ty);
        module.section(&functions);
        let mut exports = ExportSection::new();
        exports.export("run", ExportKind::Func, 1);
        module.section(&exports);
        let mut body = Function::new([(1, ValType::I32)]);
        let index = args.len() as u32;
        body.instruction(&I::I32Const(32768));
        body.instruction(&I::LocalSet(index));
        body.instruction(&I::Loop(wasm_encoder::BlockType::Empty));
        for j in 0..index {
            body.instruction(&I::LocalGet(j));
        }
        body.instruction(&I::Call(0));
        for _ in 0..results {
            body.instruction(&I::Drop);
        }
        body.instruction(&I::LocalGet(index));
        body.instruction(&I::I32Const(1));
        body.instruction(&I::I32Sub);
        body.instruction(&I::LocalTee(index));
        body.instruction(&I::BrIf(0));
        body.instruction(&I::End);
        for j in 0..index {
            body.instruction(&I::LocalGet(j));
        }
        body.instruction(&I::Call(0));
        body.instruction(&I::End);
        let mut code = CodeSection::new();
        code.function(&body);
        module.section(&code);
        let module = wasmtime::Module::new(f.store.engine(), module.finish()).unwrap();
        let instance = wasmtime::Instance::new(&mut f.store, &module, &[function.into()]).unwrap();
        let run = instance.get_func(&mut f.store, "run").unwrap();
        let mut out = vec![nil; results];
        let mut samples = Vec::new();
        for _ in 0..3 {
            let start = count(&mut perf);
            run.call(&mut f.store, args, &mut out).unwrap();
            samples.push((count(&mut perf) - start) / 32769);
        }
        samples.sort_unstable();
        eprintln!("{} {name} {}", if methods { "method-component" } else { "brand-components" }, samples[1]);
    }
}

#[path = "jsx_workloads.rs"]
mod jsx_workloads;
