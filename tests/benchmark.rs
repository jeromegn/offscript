use offscript::{BenchmarkOptions, benchmark, compile_for_benchmark};

#[test]
fn numeric_loop_allocates_nothing_and_measurements_exclude_startup() {
    let comparison = compile_for_benchmark(include_str!("../bench/native-typescript/loop.ts"), "numeric").unwrap();
    let options = BenchmarkOptions {
        argument: 25.0,
        warmup_runs: 1,
        samples: 2,
        calls_per_sample: 3,
    };
    let typed = benchmark(&comparison.typed, options).unwrap();
    let baseline = benchmark(&comparison.baseline, options).unwrap();
    let scalar = benchmark(&comparison.scalar, options).unwrap();
    assert_eq!(typed.work.result, 625.0);
    assert_eq!(baseline.work.result, 625.0);
    assert_eq!(typed.work.number_allocations, 0);
    assert_eq!(typed.work.gc_allocations, 0);
    assert_eq!(scalar.work.result, typed.work.result);
    assert_eq!(scalar.work.number_allocations, 0);
    assert_eq!(scalar.work.gc_allocations, 0);
    assert!(baseline.work.number_allocations > 25);
    assert!(typed.work.fuel < baseline.work.fuel);
    assert_eq!(typed.startup_stdout, "loop: 100\n");
    assert_eq!(baseline.startup_stdout, typed.startup_stdout);
    assert_eq!(typed.samples.len(), 2);
    // Timing itself is intentionally not asserted: it depends on the machine.
}

#[test]
fn native_record_loop_allocates_one_struct_per_iteration_without_number_boxes() {
    let comparison =
        compile_for_benchmark(include_str!("../bench/native-typescript/loop.ts"), "workload").unwrap();
    let options = BenchmarkOptions {
        argument: 25.0,
        warmup_runs: 1,
        samples: 1,
        calls_per_sample: 1,
    };
    let typed = benchmark(&comparison.typed, options).unwrap();
    let baseline = benchmark(&comparison.baseline, options).unwrap();
    let hybrid = benchmark(comparison.hybrid.as_ref().unwrap(), options).unwrap();
    let scalar = benchmark(&comparison.scalar, options).unwrap();
    assert_eq!(typed.work.result, 625.0);
    assert_eq!(baseline.work.result, typed.work.result);
    assert_eq!(hybrid.work.result, typed.work.result);
    assert_eq!(scalar.work.result, typed.work.result);
    assert_eq!(scalar.work.gc_allocations, 0);
    assert_eq!(scalar.work.number_allocations, 0);
    assert!(scalar.work.fuel < typed.work.fuel);
    assert!(!comparison.scalar_functions[1].1.contains("struct.new"));
    assert!(!comparison.scalar_functions[1].1.contains("struct.get"));
    assert_eq!(hybrid.work.number_allocations, 25);
    // Per iteration: Object (its own property map, docs/object-layout.md),
    // entries, keyed descriptor, Number. The descriptor carries its key
    // without a separate entry wrapper.
    assert_eq!(hybrid.work.gc_allocations, 25 * 4);
    assert_eq!(typed.work.number_allocations, 0);
    assert_eq!(typed.work.gc_allocations, 25);
    assert!(typed.work.fuel < hybrid.work.fuel);
    assert!(typed.work.gc_allocations < baseline.work.gc_allocations);
    assert!(typed.work.fuel < baseline.work.fuel);
}

#[test]
fn benchmark_rejects_unknown_functions_and_incompatible_signatures() {
    assert!(compile_for_benchmark("function f(): number { return 1; }", "missing").is_err());
    assert!(compile_for_benchmark("function f(): number { return 1; }", "f").is_err());
    assert!(
        compile_for_benchmark(
            "function f(x: number, y: number): number { return x + y; }",
            "f"
        )
        .is_err()
    );
}

#[test]
fn shared_native_children_are_allocated_once_and_preserve_loop_results() {
    let comparison = compile_for_benchmark(
        r#"
        function workload(n: number): number {
            let total = 0;
            for (let i = 0; i < n; i++) {
                const child = { value: i };
                const parent = { left: child, right: child };
                total += parent.left.value + parent.right.value;
            }
            return total;
        }
    "#,
        "workload",
    )
    .unwrap();
    let options = BenchmarkOptions {
        argument: 25.0,
        warmup_runs: 1,
        samples: 1,
        calls_per_sample: 1,
    };
    let typed = benchmark(&comparison.typed, options).unwrap();
    let hybrid = benchmark(comparison.hybrid.as_ref().unwrap(), options).unwrap();
    let baseline = benchmark(&comparison.baseline, options).unwrap();
    let scalar = benchmark(&comparison.scalar, options).unwrap();
    assert_eq!(typed.work.result, 600.0);
    assert_eq!(hybrid.work.result, typed.work.result);
    assert_eq!(baseline.work.result, typed.work.result);
    assert_eq!(scalar.work.result, typed.work.result);
    assert_eq!(scalar.work.gc_allocations, 0);
    assert_eq!(scalar.work.number_allocations, 0);
    assert_eq!(typed.work.gc_allocations, 50);
    assert_eq!(typed.work.number_allocations, 0);
}
