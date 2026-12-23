use offscript::{
    BenchmarkOptions, Comparison, benchmark, compile, compile_for_benchmark, execute,
};

fn run(source: &str, expected: &str) -> Comparison {
    let program = compile(source).unwrap();
    for artifact in [&program.baseline, &program.typed, &program.scalar] {
        assert_eq!(execute(&artifact.wasm).unwrap().stdout, expected);
    }
    program
}

#[test]
fn record_abi_preserves_field_order_and_shared_layouts() {
    let program = run(
        r#"
        type Point = { readonly x: number; readonly y: number };
        function mark(n: number): number { console.log(n); return n; }
        function make(n: number): Point { return { y: mark(n + 1), x: mark(n) }; }
        function keep(p: Point): Point { return p; }
        function sum(p: Point): number { return p.x + p.y; }
        const first = keep(make(2));
        console.log(sum(first));
        const second = { y: 7, x: 5 };
        console.log(sum(second));
    "#,
        "3\n2\n5\n12\n",
    );
    assert!(program.hybrid.is_none());
    assert!(!program.scalar_plan.contains("scalar replaced"));
    assert_eq!(program.typed.wat.matches("(type $fs_record_").count(), 1);
    assert!(program.specialized_functions[1].1.contains("(result (ref"));
}

#[test]
fn nested_record_calls_and_generic_exposure_preserve_provenance() {
    let program = run(
        r#"
        type Leaf = { value: number };
        type Parent = { left: Leaf; right: Leaf };
        function pair(x: Leaf): Parent { return { right: x, left: x }; }
        function identity(x: Parent): Parent { return x; }
        const leaf = { value: 3 };
        const parent = identity(pair(leaf));
        const parents: Parent[] = [];
        parents.push(parent);
        for (const entry of parents) { console.log(entry); }
        console.log(parent.left.value + leaf.value);
        const separate = { value: 7 };
        console.log(separate.value);
    "#,
        "{ right: { value: 3 }, left: { value: 3 } }\n6\n7\n",
    );
    assert_eq!(program.scalar_plan.matches("generic").count(), 2);
    assert_eq!(program.scalar_plan.matches("scalar replaced").count(), 1);
}

#[test]
fn collections_preserve_snapshots_aliases_and_later_traversals() {
    run(
        r#"
        type Entry = { value: number };
        function sum(xs: readonly Entry[]): number {
            let total = 0;
            for (const x of xs) { total += x.value; }
            return total;
        }
        const xs: Entry[] = [];
        const alias = xs;
        let value = 0.5;
        for (let i = 0; i < 40; i++) {
            alias.push({ value: value });
            value += 1;
        }
        console.log(sum(xs));
        alias.push({ value: 10 });
        console.log(xs.length);
        console.log(sum(alias));
    "#,
        "800\n41\n810\n",
    );
}

#[test]
fn empty_collections_and_unused_typed_functions_validate() {
    run(
        r#"
        type Entry = { value: number };
        function unused(x: Entry): number { return x.value; }
        const xs: Entry[] = [];
        for (const x of xs) { console.log(x.value); }
        const values: number[] = [];
        values.push(0.5);
        values.push(1.5);
        let total = 0;
        for (const value of values) { total += value; }
        console.log(xs.length + total);
        const words: string[] = [];
        words.push("done");
        for (const word of words) { console.log(word); }
    "#,
        "2\ndone\n",
    );
}

#[test]
fn retained_workload_cannot_be_scalar_replaced() {
    let program =
        compile_for_benchmark(include_str!("../../bench/native-typescript/retained.ts"), "workload").unwrap();
    let options = BenchmarkOptions {
        argument: 33.0,
        warmup_runs: 0,
        samples: 1,
        calls_per_sample: 1,
    };
    for artifact in [&program.typed, &program.scalar] {
        let result = benchmark(artifact, options).unwrap();
        assert_eq!(result.work.result, 3234.0);
        assert_eq!(result.work.number_allocations, 0);
        // 33 records, one collection wrapper, and buffers of 8, 16, 32, 64.
        assert_eq!(result.work.gc_allocations, 38);
    }
    let baseline = benchmark(&program.baseline, options).unwrap();
    assert_eq!(baseline.work.result, 3234.0);
    assert!(baseline.work.gc_allocations > 38);
    assert!(!program.scalar_plan.contains("scalar replaced"));
    assert!(
        program.scalar_functions[0]
            .1
            .contains("struct.new $fs_record_")
    );
}

#[test]
fn rejects_unproven_record_and_collection_operations() {
    for source in [
        "type P = { value: number }; function f(p: P): number { return p.value; } const x = { value: 1, extra: 2 }; console.log(f(x));",
        "type P = { value: number }; function f(xs: P[]): number { return xs.length; }",
        "const xs: number[] = []; const alias = xs; for (const x of xs) { alias.push(x); }",
        "const xs: number[] = []; xs[0] = 1;",
        "const xs: number[] = []; console.log(xs[0]);",
        "const xs: number[] = []; xs.length = 10;",
        "const xs: number[] = []; console.log(xs);",
        "const xs: number[] = [1, 2];",
        "function f(): readonly number[] { const xs: number[] = []; return xs; }",
        "type P = { value?: number }; const p: P = {};",
        "type P = { values: number[] };",
        "type P = { next: P };",
        "type Hidden = any;",
        "type P = { value: number }; function f(x: P): number { x.value = 2; return x.value; }",
        "type P = { value: number }; const xs: P[] = []; xs.push({ value: 1, extra: 2 });",
    ] {
        assert!(compile(source).is_err(), "unexpectedly accepted {source}");
    }
    for source in [
        "type P = { value: number }; function workload(p: P): number { return p.value; }",
        "type P = { value: number }; function workload(n: number): P { return { value: n }; }",
    ] {
        assert!(compile_for_benchmark(source, "workload").is_err());
    }
}
