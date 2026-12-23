use offscript::{compile, execute};

#[test]
fn hybrid_program_matches_jawsm_and_keeps_arithmetic_unboxed() {
    let compilation = compile(include_str!("../bench/native-typescript/hybrid.ts")).unwrap();
    let baseline = execute(&compilation.baseline.wasm).unwrap();
    let typed = execute(&compilation.typed.wasm).unwrap();
    assert_eq!(
        execute(&compilation.scalar.wasm).unwrap().stdout,
        typed.stdout
    );
    assert_eq!(typed.stdout, "result: 43\n");
    assert_eq!(baseline.stdout, typed.stdout);
    let arithmetic = &compilation.specialized_functions[0].1;
    assert!(arithmetic.contains("f64.mul"));
    assert!(arithmetic.contains("f64.add"));
    assert!(!arithmetic.contains("call "));
    assert!(compilation.typed.wat.contains("call $set_property_value"));
    assert!(compilation.typed.wat.contains("try_table"));
    assert!(typed.fuel < baseline.fuel);
}

#[test]
fn fractional_arithmetic_nested_records_and_boxed_addition_match() {
    let source = r#"
        function calculate(x: number): number { return (x * 2 - 1) / 4; }
        const amount = calculate(7.5);
        const record = { nested: { text: "value=", value: amount } };
        const alias = record;
        console.log(alias.nested.text + (alias.nested.value + 2));
    "#;
    let compilation = compile(source).unwrap();
    let baseline = execute(&compilation.baseline.wasm).unwrap();
    let typed = execute(&compilation.typed.wasm).unwrap();
    assert_eq!(typed.stdout, "value=5.5\n");
    assert_eq!(
        execute(&compilation.scalar.wasm).unwrap().stdout,
        typed.stdout
    );
    assert_eq!(baseline.stdout, typed.stdout);
}

#[test]
fn rejects_type_errors_and_unsupported_or_unsound_escape_hatches() {
    for source in [
        "const n: number = 'oops';",
        "const n: any = 3; console.log(n);",
        "const n = 'oops' as unknown as number; console.log(n + 1);",
        "let n: number | string = 3; n = 'oops'; console.log(n);",
        "let obj = { n: 3 }; obj = { n: 4 }; console.log(obj);",
        "const obj = { n: 3 }; obj.n = 4;",
        "const obj = { n: 3 }; console.log(obj.missing);",
        "const obj = { __proto__: { n: 3 } }; console.log(obj);",
        "function f(x: any): number { return x; } console.log(f('x'));",
        "function f(x: number = 3): number { return x; } console.log(f());",
        "function f(x: number): number { return x; } const g = f; console.log(g(3));",
        "let n = 3; function f(): number { return n; } console.log(f());",
        "// @ts-ignore\nconst n: number = 'oops';",
        "const list = [1, 2]; console.log(list[10]);",
    ] {
        assert!(compile(source).is_err(), "unexpectedly accepted {source}");
    }
}

#[test]
fn boxed_numeric_fields_roundtrip_through_aliases() {
    let compilation = compile(include_str!("../bench/native-typescript/roundtrip.ts")).unwrap();
    assert_eq!(
        execute(&compilation.baseline.wasm).unwrap().stdout,
        "roundtrip: 86\n"
    );
    assert_eq!(
        execute(&compilation.typed.wasm).unwrap().stdout,
        "roundtrip: 86\n"
    );
}

#[test]
fn immutable_fields_keep_their_value_after_numeric_source_binding_changes() {
    let compilation = compile(
        r#"
        function snapshot(x: number): number {
            let value = x;
            const record = { nested: { value: value } };
            const alias = record.nested;
            value = 100;
            return alias.value;
        }
        console.log(snapshot(3.5));
    "#,
    )
    .unwrap();
    assert_eq!(execute(&compilation.typed.wasm).unwrap().stdout, "3.5\n");
    assert_eq!(execute(&compilation.scalar.wasm).unwrap().stdout, "3.5\n");
    assert_eq!(execute(&compilation.baseline.wasm).unwrap().stdout, "3.5\n");
}

#[test]
fn loops_keep_record_provenance_and_numeric_locals_stable() {
    let compilation = compile(include_str!("../bench/native-typescript/loop.ts")).unwrap();
    assert_eq!(
        execute(&compilation.baseline.wasm).unwrap().stdout,
        "loop: 100\n"
    );
    assert_eq!(
        execute(&compilation.typed.wasm).unwrap().stdout,
        "loop: 100\n"
    );
}

#[test]
fn nested_loops_zero_iterations_and_block_scopes_match() {
    let compilation = compile(
        r#"
        function sum(n: number): number {
            let total = 0;
            for (let i = 0; i < n; i = i + 1) {
                const outer = { value: i };
                for (let j = 2; j >= 1; j--) {
                    const inner = { value: j };
                    total += outer.value + inner.value;
                }
            }
            return total;
        }
        console.log(sum(0));
        console.log(sum(3));
    "#,
    )
    .unwrap();
    assert_eq!(execute(&compilation.typed.wasm).unwrap().stdout, "0\n15\n");
    assert_eq!(execute(&compilation.scalar.wasm).unwrap().stdout, "0\n15\n");
    assert_eq!(
        execute(&compilation.baseline.wasm).unwrap().stdout,
        "0\n15\n"
    );
}

#[test]
fn rejects_mutation_that_would_invalidate_unboxing_proofs() {
    for source in [
        "const a = { value: 1 }; const b = a; b.value = 2; console.log(a.value);",
        "const a = { nested: { value: 1 } }; const b = a.nested; b.value++;",
        "const a = { value: 1 }; const b = a; for (let i = 0; i < 3; i++) { b.value = i; }",
        "function mutate(a: { value: number }): number { a.value = 2; return a.value; }",
        "let n = 1; const a = { value: n }; n = 'bad' as any; console.log(a.value);",
        "for (let i = 0; i < 3; i++) { const a = { value: i }; } console.log(a.value);",
        "function f(x: { value: number }): number { x = { value: 2 }; return x.value; }",
    ] {
        assert!(compile(source).is_err(), "unexpectedly accepted {source}");
    }
}

#[test]
fn forward_calls_and_jawsm_mangling_collisions_preserve_identity() {
    let compilation = compile(
        r#"
        function f(x: number): number { return $f(x) + 1; }
        function $f(x: number): number { return x * 2; }
        console.log(f(3));
    "#,
    )
    .unwrap();
    assert_eq!(execute(&compilation.typed.wasm).unwrap().stdout, "7\n");
    assert_eq!(execute(&compilation.scalar.wasm).unwrap().stdout, "7\n");
    assert_eq!(execute(&compilation.baseline.wasm).unwrap().stdout, "7\n");
    assert!(compilation.baseline_functions[0].1.contains("(func $f-1"));
    assert!(compilation.baseline_functions[1].1.contains("(func $f-2"));
}
