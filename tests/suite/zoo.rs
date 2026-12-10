use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

// Keep the complete upstream workload and setup, replacing only the timed
// RunSuites invocation with a single checked execution. Full stock scores are
// measured separately by scripts/bench-zoo-generalization.py.
fn check_workload(stock: &str, driver: &str, expected: &str) {
    for (optimize_numbers, optimize_additions) in [(false, false), (true, false), (true, true)] {
        check_with_options(
            stock,
            driver,
            expected,
            JavascriptOptions {
                optimize_numbers,
                optimize_additions,
                ..Default::default()
            },
        );
    }
}

fn check_with_options(stock: &str, driver: &str, expected: &str, options: JavascriptOptions) {
    let (setup, _) = stock
        .split_once("BenchmarkSuite.RunSuites({ NotifyResult: PrintResult,")
        .unwrap();
    let source = format!("{setup}\n{driver}");
    let artifact = compile_javascript_with_options(&source, options).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        expected,
        "numbers={}, additions={}",
        options.optimize_numbers,
        options.optimize_additions
    );
}

#[test]
fn raytrace_scene_checksum_in_all_numeric_modes() {
    check_workload(
        include_str!("../../vendor/javascript-zoo/bench/raytrace.js"),
        "renderScene(); print(checkNumber);",
        "2321\n",
    );
}

#[test]
fn richards_scheduler_counts_in_all_numeric_modes() {
    check_workload(
        include_str!("../../vendor/javascript-zoo/bench/richards.js"),
        r#"
        var schedule = Scheduler.prototype.schedule;
        Scheduler.prototype.schedule = function () {
            schedule.call(this);
            print(this.queueCount + "," + this.holdCount);
        };
        runRichards();
        "#,
        "2322,928\n",
    );
}

#[test]
fn deltablue_chain_and_projection_checks_in_all_numeric_modes() {
    check_workload(
        include_str!("../../vendor/javascript-zoo/bench/deltablue.js"),
        "BenchmarkSuite.ResetRNG(); deltaBlue(); print('deltablue ok');",
        "deltablue ok\n",
    );
}

#[test]
fn crypto_original_rsa_encrypt_decrypt_round_trip() {
    check_with_options(
        include_str!("../../vendor/javascript-zoo/bench/crypto.js"),
        r#"
        BenchmarkSuite.ResetRNG();
        // A fixed initial RNG pool plus 21 rounds reaches a carry-propagation
        // case containing x_array[++j]++. A single random round often misses it.
        rng_state = null; rng_pool = []; rng_pptr = 0;
        var word = 1;
        for (var index = 0; index < 256; index++) {
            word = (word * 1664525 + 1013904223) >>> 0;
            rng_pool[index] = word >>> 24;
        }
        rng_seed_time();
        for (var round = 0; round < 21; round++) { encrypt(); decrypt(); }
        print('crypto ok');
        "#,
        "crypto ok\n",
        JavascriptOptions::default(),
    );
}

#[test]
fn splay_full_tree_preserves_size_order_and_uniqueness() {
    // Retain all 8,000 nodes and the original payload depth, setup and teardown.
    check_with_options(
        include_str!("../../vendor/javascript-zoo/bench/splay.js"),
        "BenchmarkSuite.ResetRNG(); SplaySetup(); SplayRun(); if (!(SplayRMS() >= 0)) throw new Error('invalid RMS'); SplayTearDown(); print('splay ok');",
        "splay ok\n",
        JavascriptOptions::default(),
    );
}
