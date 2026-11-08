use ferroscript::{StatefulEntrypoints, capture_state, compile_stateful};

fn entries() -> StatefulEntrypoints<'static> {
    StatefulEntrypoints {
        setup: "setup",
        step: "step",
        inspect: "inspect",
    }
}

#[test]
fn constants_and_parameter_updates_agree_with_generic_execution() {
    let program = ferroscript::compile(
        "const BASE = 6; const SCALE = 2; function compute(n: number): number { const saved = { value: n }; ++n; n *= SCALE; n = n + 1; return n + BASE + saved.value; } console.log(compute(2));",
    ).unwrap();
    for artifact in [&program.typed, &program.scalar, &program.baseline] {
        assert_eq!(ferroscript::execute(&artifact.wasm).unwrap().stdout, "15\n");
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
    let artifact = ferroscript::compile_native(source).unwrap();
    assert_eq!(
        ferroscript::execute(&artifact.wasm).unwrap().stdout,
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
            ferroscript::compile_native(source).is_err(),
            "accepted {source}"
        );
    }
}
