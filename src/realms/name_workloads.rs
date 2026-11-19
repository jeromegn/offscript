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
