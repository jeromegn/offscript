use offscript::{StatefulEntrypoints, capture_state, compile_stateful};

fn entries() -> StatefulEntrypoints<'static> {
    StatefulEntrypoints {
        setup: "setup",
        step: "step",
        inspect: "inspect",
    }
}

#[test]
fn constants_and_parameter_updates_agree_with_generic_execution() {
    let program = offscript::compile(
        "const BASE = 6; const SCALE = 2; function compute(n: number): number { const saved = { value: n }; ++n; n *= SCALE; n = n + 1; return n + BASE + saved.value; } console.log(compute(2));",
    ).unwrap();
    for artifact in [&program.typed, &program.scalar, &program.baseline] {
        assert_eq!(offscript::execute(&artifact.wasm).unwrap().stdout, "15\n");
    }
}

fn values(input: &str, frames: &[usize], count: usize) -> Vec<Vec<Vec<f64>>> {
    let program = compile_stateful(input, entries()).expect("compile native source");
    [&program.typed, &program.scalar]
        .iter()
        .map(|artifact| {
            capture_state(artifact, frames, count)
                .unwrap()
                .iter()
                .map(|snapshot| {
                    snapshot
                        .values
                        .iter()
                        .map(|bits| f64::from_bits(u64::from_str_radix(bits, 16).unwrap()))
                        .collect()
                })
                .collect()
        })
        .collect()
}

#[test]
fn named_constants_direct_reads_and_length_loops() {
    let input = r#"
        const WIDTH = 3;
        const PADDING = 1;
        const SIZE = (WIDTH + PADDING) * 2;
        type State = { data: Float64Array };
        function setup(): State {
            const half = SIZE / 2;
            const length = half + half;
            return { data: new Float64Array(length) };
        }
        function step(s: State): number {
            for (let i = 0; i < s.data.length; ++i) {
                s.data[i] += i + 0.5;
            }
            return 0;
        }
        function inspect(s: State, n: number): number {
            const i = n | 0;
            let result = 0;
            if (i >= 0 && i < s.data.length) { result = s.data[i]; }
            return result;
        }
    "#;
    for variant in values(input, &[0, 1, 2], 8) {
        for (frame, snapshot) in variant.iter().enumerate() {
            for (index, value) in snapshot.iter().enumerate() {
                assert_eq!(*value, frame as f64 * (index as f64 + 0.5));
            }
        }
    }
}

#[test]
fn folded_numeric_constants_preserve_binary64_values() {
    let input = r#"
        const NEGATIVE_ZERO = -0;
        const FRACTION = 0.1 + 0.2;
        const ROUNDED = (9007199254740992 + 1) - 9007199254740992;
        type State = { data: Float64Array };
        function setup(): State { return { data: new Float64Array(4) }; }
        function step(s: State): number {
            s.data[0] = NEGATIVE_ZERO; s.data[1] = FRACTION;
            s.data[2] = ROUNDED; s.data[3] = 1 / NEGATIVE_ZERO;
            return 0;
        }
        function inspect(s: State, n: number): number {
            const i = n | 0; let out = 0;
            if(i >= 0 && i < 4) { out = s.data[i]; }
            return out;
        }
    "#;
    for variant in values(input, &[1], 4) {
        for (actual, expected) in variant[0]
            .iter()
            .zip([-0.0, 0.1 + 0.2, 0.0, f64::NEG_INFINITY])
        {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }
}

#[test]
fn buffer_swaps_capture_values_and_compound_updates_preserve_order() {
    let input = r#"
        type State = { a: Float64Array, b: Float64Array, control: Float64Array };
        function setup(): State {
            const a = new Float64Array(8);
            const b = new Float64Array(8);
            a[0] = 5; b[0] = 10;
            return { a: a, b: b, control: new Float64Array(4) };
        }
        function choose(s: State): Float64Array { s.control[0]++; return s.a; }
        function rhs(s: State): number { s.a[0] = 100; ++s.control[1]; return 2; }
        function swap(a: Float64Array, b: Float64Array): void {
            let saved = a; a = b; b = saved;
            a[1] = 11; b[1] = 22;
        }
        function adjust(value: number): number { ++value; value *= 2; --value; value /= 2; return value; }
        function step(s: State): number {
            choose(s)[0] += rhs(s);
            let current = s.a;
            const captured = { values: current };
            current = s.b;
            current[0] *= 3;
            captured.values[0]++;
            swap(s.a, s.b);
            s.control[2] = adjust(4);
            return 0;
        }
        function inspect(s: State, n: number): number {
            let out = 0;
            if(n === 0) { out = s.a[0]; }
            if(n === 1) { out = s.b[0]; }
            if(n === 2) { out = s.a[1]; }
            if(n === 3) { out = s.b[1]; }
            if(n === 4) { out = s.control[0]; }
            if(n === 5) { out = s.control[1]; }
            if(n === 6) { out = s.control[2]; }
            return out;
        }
    "#;
    for variant in values(input, &[1], 7) {
        assert_eq!(variant[0], [8.0, 30.0, 22.0, 11.0, 1.0, 1.0, 4.5]);
    }
}

fn source(step: &str, inspect: &str) -> String {
    format!(
        "type State = {{ big: Float64Array, small: Float64Array }};\
        function setup(): State {{ return {{ big: new Float64Array(8), small: new Float64Array(2) }}; }}\
        function step(s: State): number {{ {step} return 0; }}\
        function inspect(s: State, n: number): number {{ {inspect} }}"
    )
}

#[test]
fn direct_reads_and_mutable_aliases_still_require_static_bounds() {
    for read in [
        "s.big[n]",
        "s.big[8]",
        "s.big[-1]",
        "s.big[0.5]",
        "s.big[0/0]",
    ] {
        let error = compile_stateful(&source("", &format!("return {read};")), entries())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("bounds proof"), "{read}: {error}");
    }
    for step in [
        "s.big[8] += 1;",
        "++s.small[2];",
        "let a = s.big; a = s.small; a[7] = 1;",
        "let a = s.big; for(let i = 0; i < a.length; i++) { a = s.small; a[i] += 1; }",
        "let a = s.big; const keep = { values: a }; a = s.small; a[7] = keep.values[0];",
    ] {
        let error = compile_stateful(&source(step, "return 0;"), entries())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("bounds proof"), "{step}: {error}");
    }
    let input = source("", "return 0;").replace(
        "function step(s: State): number {",
        "function write(a: Float64Array, b: Float64Array): void { a = b; a[7] = 1; } function step(s: State): number { write(s.big, s.small);",
    );
    assert!(compile_stateful(&input, entries()).is_err());
}

#[test]
fn constant_sizes_reject_effects_mutation_forward_reads_and_shadowing() {
    for replacement in [
        "new Float64Array(-1)",
        "new Float64Array(1.5)",
        "new Float64Array(1/0)",
        "new Float64Array(0/0)",
        "new Float64Array(1073741825)",
    ] {
        assert!(
            compile_stateful(
                &source("", "return 0;").replace("new Float64Array(8)", replacement),
                entries()
            )
            .is_err(),
            "{replacement}"
        );
    }
    for prefix in [
        "let SIZE = 8;",
        "const SIZE = length(); function length(): number { return 8; }",
        "const SIZE = LATER; const LATER = 8;",
        // The read happens before LATER is initialized, despite a hoisted fn.
        "const EARLY = read(); const LATER = 8; const SIZE = 8; function read(): number { return LATER; }",
    ] {
        let input = format!(
            "{prefix}{}",
            source("", "return 0;").replace("new Float64Array(8)", "new Float64Array(SIZE)")
        );
        assert!(compile_stateful(&input, entries()).is_err(), "{prefix}");
    }
    for local in ["let SIZE = 4;", "const SIZE = 4;"] {
        let input = format!("const SIZE = 8;{}", source(local, "return SIZE;"));
        assert!(compile_stateful(&input, entries()).is_err(), "{local}");
    }
    let input = source("", "return 0;")
        .replace(
            "function setup(): State {",
            "function setup(): State { let size = 8; size = 2;",
        )
        .replace("new Float64Array(8)", "new Float64Array(size)");
    assert!(compile_stateful(&input, entries()).is_err());
}

#[test]
fn native_classes_use_mutable_record_layouts_and_direct_methods() {
    let source = r#"
        class Pair {
            x: number;
            y: number;
            constructor(x: number, y: number) { this.y = y; this.x = x; }
            sum(extra: number): number { return this.x + this.y + extra; }
            set(x: number): void { this.x = x; }
        }
        function make(x: number): Pair { return new Pair(x, x + 1); }
        const p = make(3);
        const alias = p;
        p.set(10);
        alias.y = 20;
        console.log(p.sum(2));
        console.log(new Pair(1, 2).sum(3));
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        offscript::execute(&artifact.wasm).unwrap().stdout,
        "32\n6\n"
    );
    assert!(artifact.wat.contains("(mut f64)"));
    assert!(artifact.wat.contains("struct.set $fs_record_"));
}

#[test]
fn native_classes_reject_unsupported_observable_semantics() {
    for source in [
        "class A { x: number = 1; constructor() {} }",
        "class A { static x: number = 1; constructor() {} }",
        "class A { #x: number = 1; constructor() {} }",
        "class A { get x(): number { return 1; } constructor() {} }",
        "class A { x: number; constructor(x: number) { this.x = x; this.x = x; } }",
        "class A { constructor() {} } class B extends A { constructor() { super(); } }",
        "class A { constructor() {} } console.log({ a: new A() });",
    ] {
        assert!(
            offscript::compile_native(source).is_err(),
            "accepted {source}"
        );
    }
}

#[test]
fn native_nullable_values_narrow_across_calls_returns_and_aliases() {
    let source = r#"
        class Leaf { x: number; constructor(x: number) { this.x = x; } }
        class Box { leaf: Leaf | null; constructor(leaf: Leaf | null) { this.leaf = leaf; } }
        function choose(n: number): Leaf | null {
            if (n > 0) { return new Leaf(n); }
            return null;
        }
        function read(p: Leaf | null): number {
            if (p === null) { return 0; }
            return p.x;
        }
        function numeric(n: number | null): number {
            if (null !== n) { return n + 1; }
            return 0;
        }
        function text(s: string | null): string | null { return s; }
        const box = new Box(choose(4));
        console.log(read(box.leaf));
        box.leaf = null;
        console.log(read(box.leaf));
        console.log(numeric(9));
        console.log(numeric(null));
        console.log(text(null));
        console.log(text("yes"));
        let value: Leaf | null = null;
        value = choose(5);
        if (value !== null) { console.log(value.x); }
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        offscript::execute(&artifact.wasm).unwrap().stdout,
        "4\n0\n10\n0\nnull\nyes\n5\n"
    );
}

#[test]
fn native_nullable_record_fields_preserve_generic_null_values() {
    let source = r#"
        type Leaf = { x: number };
        type Box = { leaf: Leaf | null; n: number | null; text: string | null };
        function make(n: number): Box { return { text: null, n: n, leaf: null }; }
        const box = make(3);
        console.log(box);
        console.log(box.leaf);
        console.log(box.n);
        const n = box.n;
        if (n !== null) { console.log(n + 1); }
        console.log(box.text);
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        offscript::execute(&artifact.wasm).unwrap().stdout,
        "{ text: null, n: 3, leaf: null }\nnull\n3\n4\nnull\n"
    );
}

#[test]
fn native_nullable_dereference_throws_javascript_type_error_after_alias_mutation() {
    let source = r#"
        class Leaf { x: number; constructor(x: number) { this.x = x; } }
        class Box { leaf: Leaf | null; constructor(leaf: Leaf | null) { this.leaf = leaf; } }
        function clear(box: Box): void { box.leaf = null; }
        const box = new Box(new Leaf(7));
        if (box.leaf !== null) {
            clear(box);
            console.log(box.leaf.x);
        }
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        catch_native_error(&artifact),
        "TypeError: Cannot access a property of null\n"
    );
}

fn catch_native_error(artifact: &offscript::Artifact) -> String {
    // Catch the native exception in a Wasm wrapper, so the test distinguishes
    // JavaScript TypeError objects from an uncatchable null-dereference trap.
    let wat = artifact.wat.replace(
        "call $typed_main",
        r#"
        block $native_null_done
          block $native_null_catch (result anyref)
            try_table (catch $JSException $native_null_catch)
              call $typed_main
              br $native_null_done
            end
            unreachable
          end
          call $ToString
          call $create_arguments_1
          call $log
        end
    "#,
    );
    let wasm = wat::parse_str(wat).unwrap();
    offscript::execute(&wasm).unwrap().stdout
}

#[test]
fn native_nullable_write_preserves_rhs_effects_before_type_error() {
    let source = r#"
        class Leaf { x: number; constructor(x: number) { this.x = x; } }
        class Box { leaf: Leaf | null; constructor(leaf: Leaf | null) { this.leaf = leaf; } }
        function clear(box: Box): void { box.leaf = null; }
        function rhs(): number { console.log(8); return 1; }
        const box = new Box(new Leaf(7));
        if (box.leaf !== null) {
            clear(box);
            box.leaf.x = rhs();
        }
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        catch_native_error(&artifact),
        "8\nTypeError: Cannot access a property of null\n"
    );
}

#[test]
fn native_annotated_immutable_record_keeps_scalar_field_order() {
    let artifact = offscript::compile_native(
        "type P = { x: number; y: number }; const p: P = { y: 2, x: 1 }; console.log(p.x);",
    )
    .unwrap();
    assert_eq!(offscript::execute(&artifact.wasm).unwrap().stdout, "1\n");
}

#[test]
fn native_recursive_classes_preserve_mutable_cycles_and_method_receivers() {
    let source = r#"
        class A {
            value: number; b: B | null;
            constructor(value: number, b: B | null) { this.value = value; this.b = b; }
            read(): number { return this.value; }
        }
        class B {
            a: A | null;
            constructor(a: A | null) { this.a = a; }
        }
        const a = new A(7, null);
        const b = new B(a);
        a.b = b;
        const roundtrip = a.b.a;
        if (roundtrip !== null) {
            console.log(roundtrip.read());
            roundtrip.value = 9;
        }
        console.log(a.value);
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        offscript::execute(&artifact.wasm).unwrap().stdout,
        "7\n9\n"
    );
}

#[test]
fn native_recursive_records_are_cycle_safe_and_structurally_compatible() {
    let source = r#"
        type Node = { value: number; next: Node | null };
        type Other = { next: Other | null; value: number };
        type Outer = { empty: {} };
        function sum(node: Node | null): number {
            if (node === null) { return 0; }
            return node.value + sum(node.next);
        }
        const node: Other = { value: 3, next: { next: null, value: 4 } };
        const empty: Outer = { empty: {} };
        console.log(sum(node));
        const local: Node = { value: 8, next: null };
        console.log(local.value);
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        offscript::execute(&artifact.wasm).unwrap().stdout,
        "7\n8\n"
    );
    assert!(artifact.wat.contains("struct.new $fs_record_"));
}

#[test]
fn native_recursive_nonnullable_cycles_and_undefined_unions_are_rejected() {
    for source in [
        "type Bad = { next: Bad }; console.log(1);",
        "type A = { b: B }; type B = { a: A }; console.log(1);",
        "type Bad = number | undefined; console.log(1);",
    ] {
        assert!(
            offscript::compile_native(source).is_err(),
            "accepted {source}"
        );
    }
}

#[test]
fn native_binarytrees_acceptance_at_six() {
    let source =
        include_str!("../../bench/plb/binarytrees-native.ts").replace("Deno.args[0]", "\"6\"");
    let artifact = offscript::compile_native(&source).unwrap();
    assert_eq!(
        offscript::execute(&artifact.wasm).unwrap().stdout,
        "stretch tree of depth 7\t check: 255\n64\t trees of depth 4\t check: 1984\n16\t trees of depth 6\t check: 2032\nlong lived tree of depth 6\t check: 127\n"
    );
}

#[test]
fn native_linked_runtime_preserves_recursive_layouts_and_native_values() {
    let source = include_str!("../../bench/plb/binarytrees-native.ts").replace("Deno.args[0]", "\"6\"");
    let linked = offscript::compile_native_linked(&source).unwrap();
    let whole = offscript::compile_native(&source).unwrap();
    assert!(linked.wasm.len() < whole.wasm.len() / 4);
    let options = offscript::RunOptions::default;
    assert_eq!(offscript::run_program(&linked.wasm, options()).unwrap(),
        offscript::run_program(&whole.wasm, options()).unwrap());
    let source = r#"
        class Cell {
            text: string; next: Cell | null;
            constructor(text: string, next: Cell | null) { this.text = text; this.next = next; }
            value(): string { return this.text; }
        }
        const c: Cell = new Cell("hello", null);
        c.next = c;
        function renderNullable(item: string | null): string { if (item === null) return "null"; return item; }
        function readNext(cell: Cell): string {
            const tail: Cell | null = cell.next;
            if (tail !== null) return tail.value();
            return "bad";
        }
        console.log(renderNullable(c.value()) + " " + renderNullable(null) + " " + readNext(c));
    "#;
    let linked = offscript::compile_native_linked(source).unwrap();
    assert_eq!(offscript::run_program(&linked.wasm, options()).unwrap(), "hello null hello\n");
}

#[test]
fn native_linked_runtime_matches_existing_examples() {
    for source in [
        include_str!("../../bench/native-typescript/hybrid.ts"),
        include_str!("../../bench/native-typescript/loop.ts"),
        include_str!("../../bench/native-typescript/records.ts"),
        include_str!("../../bench/native-typescript/retained.ts"),
        include_str!("../../bench/native-typescript/roundtrip.ts"),
    ] {
        let whole = offscript::compile_native(source).unwrap();
        let linked = offscript::compile_native_linked(source).unwrap();
        assert_eq!(offscript::run_program(&linked.wasm, Default::default()).unwrap(),
            offscript::run_program(&whole.wasm, Default::default()).unwrap());
    }
}

#[test]
fn native_linked_null_dereference_preserves_javascript_exception() {
    let source = r#"
        class Leaf { x: number; constructor(x: number) { this.x = x; } }
        class Box { leaf: Leaf | null; constructor(leaf: Leaf | null) { this.leaf = leaf; } }
        function clear(box: Box): void { box.leaf = null; }
        const box = new Box(new Leaf(7));
        if (box.leaf !== null) { clear(box); console.log(box.leaf.x); }
    "#;
    let artifact = offscript::compile_native_linked(source).unwrap();
    let error = offscript::run_program(&artifact.wasm, Default::default()).unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("Cannot access a property of null"), "{message}");
    assert!(message.contains("thrown Wasm exception"), "{message}");
}

#[test]
fn native_conditional_and_shift_preserve_effects_and_js_integer_conversion() {
    let source = r#"
        function mark(n: number): number { console.log(n); return n; }
        const a = 1 > 0 ? mark(1) : mark(2);
        const b = 0 > 1 ? mark(3) : mark(4);
        console.log(a + b);
        console.log(4294967297 << 33);
        console.log(-1 << 0);
        console.log(1 << 31);
    "#;
    let artifact = offscript::compile_native(source).unwrap();
    assert_eq!(
        offscript::execute(&artifact.wasm).unwrap().stdout,
        "1\n4\n5\n2\n-1\n-2147483648\n"
    );
}

#[test]
fn native_contextual_nested_records_keep_scalar_initializer_order() {
    let artifact = offscript::compile_native("type Leaf = { x: number; y: number }; type Outer = { leaf: Leaf }; const p: Outer = { leaf: { y: 2, x: 1 } }; console.log(p.leaf.x);").unwrap();
    assert_eq!(offscript::execute(&artifact.wasm).unwrap().stdout, "1\n");
}

#[test]
fn native_numeric_string_coercion_preserves_runtime_conversion() {
    let source = r#"
        function convert(s: string): number { return +s; }
        console.log(+"0015");
        console.log(convert("  42  "));
        console.log(convert("0x10"));
        console.log(convert(""));
        console.log(convert("no"));
    "#;
    for artifact in [offscript::compile_native(source).unwrap(),
        offscript::compile_native_linked(source).unwrap()] {
        assert_eq!(offscript::run_program(&artifact.wasm, Default::default()).unwrap(),
            "15\n42\n16\n0\nNaN\n");
    }
}

#[test]
fn native_string_concat_preserves_operand_effects_and_number_formatting() {
    let source = r#"
        function right(): string { console.log("right"); return "😀"; }
        function number(): number { console.log("number"); return 1 / 0; }
        console.log(12 + right());
        console.log("x" + number());
        console.log("" + -0);
        console.log(0 / 0 + "x");
        console.log("a" + "b");
    "#;
    for artifact in [offscript::compile_native(source).unwrap(),
        offscript::compile_native_linked(source).unwrap()] {
        assert_eq!(offscript::run_program(&artifact.wasm, Default::default()).unwrap(),
            "right\n12😀\nnumber\nxInfinity\n0\nNaNx\nab\n");
    }
}
