use ferroscript::{Comparison, compile, execute};

fn run_all(source: &str) -> (Comparison, String) {
    let comparison = compile(source).unwrap();
    let baseline = execute(&comparison.baseline.wasm).unwrap().stdout;
    let hybrid = execute(&comparison.hybrid.as_ref().unwrap().wasm)
        .unwrap()
        .stdout;
    let native = execute(&comparison.typed.wasm).unwrap().stdout;
    let scalar = execute(&comparison.scalar.wasm).unwrap().stdout;
    assert_eq!(baseline, hybrid);
    assert_eq!(baseline, native);
    assert_eq!(baseline, scalar);
    (comparison, native)
}

#[test]
fn native_fields_preserve_source_evaluation_order_and_mixed_types() {
    let (comparison, output) = run_all(
        r#"
        function observe(value: number): number { console.log(value); return value; }
        const record = { second: observe(2), first: observe(1), label: "sum=" };
        const alias = record;
        console.log(alias.label + (alias.first + record.second));
    "#,
    );
    assert_eq!(output, "2\n1\nsum=3\n");
    assert!(
        comparison
            .record_plan
            .contains("native immutable Wasm GC struct")
    );
    assert!(!comparison.record_plan.contains("generic"));
    assert!(
        comparison
            .typed
            .wat
            .contains("struct.get $fs_record_0 $field_0")
    );
    assert!(comparison.typed.wat.contains("(field $field_0 f64)"));
    assert!(comparison.typed.wat.contains("(field $field_2 anyref)"));
    assert!(!comparison.scalar.wat.contains("(type $fs_record_"));
    assert!(comparison.scalar_plan.contains("scalar replaced"));
}

#[test]
fn escaping_parent_keeps_shared_descendants_generic_from_creation() {
    let (comparison, output) = run_all(
        r#"
        const child = { value: 3 };
        const parent = { left: child, right: child };
        const alias = parent.left;
        console.log(alias.value);
        console.log(parent);
        console.log(alias.value + parent.right.value);
    "#,
    );
    assert!(output.starts_with("3\n"));
    assert!(output.ends_with("6\n"));
    assert_eq!(comparison.record_plan.matches("generic").count(), 2);
    assert!(!comparison.typed.wat.contains("(type $fs_record_"));
    assert_eq!(comparison.scalar_plan.matches("generic").count(), 2);
    assert!(!comparison.scalar_plan.contains("scalar replaced"));
}

#[test]
fn escaping_child_can_live_in_native_parent_without_copying() {
    let (comparison, output) = run_all(
        r#"
        const leaf = { value: 7 };
        const parent = { leaf: leaf, label: "value=" };
        const other = { value: 5 };
        const alias = parent.leaf;
        console.log(alias);
        console.log(parent.label + (parent.leaf.value + other.value));
    "#,
    );
    assert!(output.ends_with("value=12\n"));
    assert_eq!(comparison.record_plan.matches("generic").count(), 1);
    assert_eq!(
        comparison.record_plan.matches("native immutable").count(),
        2
    );
    assert!(!comparison.typed.wat.contains("(type $fs_record_0"));
    assert!(comparison.typed.wat.contains("(type $fs_record_1"));
    assert_eq!(comparison.scalar_plan.matches("generic").count(), 1);
    assert_eq!(comparison.scalar_plan.matches("scalar replaced").count(), 2);
    assert!(!comparison.scalar.wat.contains("(type $fs_record_"));
}

#[test]
fn equal_shapes_do_not_merge_allocation_sites_or_escape_decisions() {
    let (comparison, output) = run_all(
        r#"
        const escaped = { value: 1 };
        const closed = { value: 2 };
        const alias = escaped;
        console.log(alias);
        console.log(closed.value);
    "#,
    );
    assert!(output.ends_with("2\n"));
    assert_eq!(comparison.record_plan.matches("generic").count(), 1);
    assert_eq!(
        comparison.record_plan.matches("native immutable").count(),
        1
    );
    assert!(!comparison.typed.wat.contains("(type $fs_record_0"));
    assert!(comparison.typed.wat.contains("(type $fs_record_1"));
}

#[test]
fn scalar_replacement_preserves_argument_order_and_unused_initializers() {
    let (_, output) = run_all(
        r#"
        function mark(n: number): number { console.log(n); return n; }
        function sum(a: number, b: number): number { return a + b; }
        console.log(sum(mark(1), ({ unused: mark(2), value: mark(3) }).value));
        console.log(mark(5) + ({ value: mark(6) }).value);
        const unused = { unused: mark(7), nested: { value: mark(8) } };
        const leaf = { value: mark(9) };
        const tree = { left: leaf, right: leaf };
        const alias = tree;
        console.log(alias.left.value + tree.right.value);
    "#,
    );
    assert_eq!(output, "1\n2\n3\n4\n5\n6\n11\n7\n8\n9\n18\n");
}

#[test]
fn scalar_effects_in_loop_conditions_and_updates_run_on_every_evaluation() {
    let (_, output) = run_all(
        r#"
        function mark(n: number): number { console.log(n); return n; }
        function sum(n: number): number {
            let total = 0;
            for (let i = 0; ({ value: mark(i) }).value < n;
                 i += ({ step: mark(10) }).step / 10) {
                const record = { value: i };
                const alias = record;
                total += alias.value;
            }
            return total;
        }
        console.log(sum(0));
        console.log(sum(2));
    "#,
    );
    assert_eq!(output, "0\n0\n0\n10\n1\n10\n2\n1\n");
}

#[test]
fn shared_record_dags_do_not_expand_or_reevaluate_initializers() {
    let mut source = String::from(
        "function mark(n: number): number { console.log(n); return n; }\n\
         const r0 = { value: mark(7) };\n",
    );
    // Keep the four-way test small: the frozen hybrid compiler deep-clones
    // record shapes. The scalar pass has a separate 24-level IR stress test.
    for i in 1..=8 {
        source.push_str(&format!(
            "const r{i} = {{ left: r{}, right: r{} }};\n",
            i - 1,
            i - 1
        ));
    }
    source.push_str(&format!("console.log(r8{}.value);", ".left".repeat(8)));
    let (comparison, output) = run_all(&source);
    assert_eq!(output, "7\n7\n");
    assert_eq!(comparison.scalar_plan.matches("scalar replaced").count(), 9);
    assert!(!comparison.scalar.wat.contains("(type $fs_record_"));
    assert!(comparison.scalar_ir.len() < 20_000);
}

#[test]
fn discarded_records_keep_initializer_effects() {
    let comparison = compile(
        r#"
        function mark(n: number): number { console.log(n); return n; }
        ({ unused: mark(7), nested: { value: mark(8) } });
    "#,
    )
    .unwrap();
    // Pinned JAWSM treats a parenthesized expression's result as used, leaving
    // it on the stack here. Compare the three Ferroscript paths instead.
    for artifact in [
        comparison.hybrid.as_ref().unwrap(),
        &comparison.typed,
        &comparison.scalar,
    ] {
        assert_eq!(execute(&artifact.wasm).unwrap().stdout, "7\n8\n");
    }
    assert!(!comparison.scalar.wat.contains("(type $fs_record_"));
}
