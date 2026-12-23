use offscript::{StatefulEntrypoints, capture_state, compile_stateful};

fn entries() -> StatefulEntrypoints<'static> {
    StatefulEntrypoints {
        setup: "setup",
        step: "step",
        inspect: "inspect",
    }
}

fn source(step: &str, inspect: &str) -> String {
    format!(
        "type State = {{ values: Float64Array }}; function setup(): State {{ return {{ values: new Float64Array(8) }}; }} function step(s: State): number {{ {step} return 0; }} function inspect(s: State, n: number): number {{ {inspect} }}"
    )
}

#[test]
fn buffers_preserve_aliases_initialization_and_bounds() {
    let input = source(
        "const alias = s.values; for (let i = 0; i < 8; i++) { alias[i] = (alias[i] ?? 0) + i + 0.5; }",
        "const i = n | 0; let out = 0; if(i >= 0 && i < 8) { out = s.values[i] ?? 0; } return out;",
    );
    let program = compile_stateful(&input, entries()).unwrap();
    for artifact in [&program.typed, &program.scalar] {
        let snapshots = capture_state(artifact, &[0, 1, 2], 8).unwrap();
        for (frame, snapshot) in snapshots.iter().enumerate() {
            for (index, bits) in snapshot.values.iter().enumerate() {
                let value = f64::from_bits(u64::from_str_radix(bits, 16).unwrap());
                assert_eq!(value, (index as f64 + 0.5) * frame as f64);
            }
        }
    }
}

#[test]
fn buffers_reject_unproven_indices_and_alias_escape() {
    for body in [
        "s.values[n] ?? 0",
        "s.values[8] ?? 0",
        "s.values[-1] ?? 0",
        "s.values[0.5] ?? 0",
    ] {
        let input = source("", &format!("return {body};"));
        assert!(
            compile_stateful(&input, entries()).is_err(),
            "accepted {body}"
        );
    }
    for step in [
        "for (let i = 0; i < 8; i++) { i += 1; s.values[i] = 1; }",
        "let end = 8; for (let i = 0; i < end; i++) { end += 1; s.values[i] = 1; }",
        "for (let i = 0; i < 8; i++) { s.values[i+1] = 1; }",
        "const i = 0 / 0; s.values[i] = 1;",
        "let i = 0; for (let j = 0; j < 10; j++) { s.values[i] = 1; i++; }",
        "console.log(s);",
        "let i = 0 / 0; if(i < 0) { i = 0; } if(i > 7) { i = 7; } s.values[i] = 1;",
        "let i = 0.5; if(i >= 0 && i < 8) { s.values[i] = 1; }",
    ] {
        assert!(
            compile_stateful(&source(step, "return 0;"), entries()).is_err(),
            "accepted {step}"
        );
    }
}

#[test]
fn int32_conversion_matches_javascript_edges() {
    let cases = [
        ("-0", 0.0),
        ("-1.9", -1.0),
        ("1.9", 1.0),
        ("2147483647", 2147483647.0),
        ("2147483648", -2147483648.0),
        ("4294967295", -1.0),
        ("4294967296", 0.0),
        ("4294967297", 1.0),
        ("-4294967297", -1.0),
        ("9007199254740991", -1.0),
        ("9007199254740992", 0.0),
        ("19342813113834064647815168", -2147483648.0),
        ("19342813113834066795298816", 0.0),
        ("0 / 0", 0.0),
        ("1 / 0", 0.0),
        ("-1 / 0", 0.0),
        ("Math.sqrt(-1)", 0.0),
        ("Math.sqrt(81)", 9.0),
    ];
    let mut inspect = String::from("let out = 0;");
    for (i, (value, _)) in cases.iter().enumerate() {
        inspect.push_str(&format!("if(n === {i}) {{ out = ({value}) | 0; }}"));
    }
    inspect.push_str("return out;");
    let program = compile_stateful(&source("", &inspect), entries()).unwrap();
    for artifact in [&program.typed, &program.scalar] {
        let snapshots = capture_state(artifact, &[0], cases.len()).unwrap();
        for ((expr, expected), bits) in cases.iter().zip(&snapshots[0].values) {
            assert_eq!(*bits, format!("{:016x}", f64::to_bits(*expected)), "{expr}");
        }
    }
}

#[test]
fn buffer_length_proof_accounts_for_every_allocation() {
    let input = "type State = { a: Float64Array, b: Float64Array };\
      function setup(): State { return { a: new Float64Array(8), b: new Float64Array(2) }; }\
      function write(a: Float64Array): void { a[7] = 1; }\
      function step(s: State): number { write(s.a); write(s.b); return 0; }\
      function inspect(s: State, n: number): number { return 0; }";
    assert!(compile_stateful(input, entries()).is_err());
}

#[test]
fn navier_port_checks_and_preserves_checksum() {
    let program =
        compile_stateful(include_str!("../../bench/native-typescript/navier-stokes.ts"), entries()).unwrap();
    let snapshots = capture_state(&program.scalar, &[15], 16900).unwrap();
    let sum: i32 = snapshots[0].values[7000..7100]
        .iter()
        .map(|bits| (f64::from_bits(u64::from_str_radix(bits, 16).unwrap()) * 10.0) as i32)
        .sum();
    assert_eq!(sum, 77);
}
