use super::compile;
use proc_macro2::TokenStream;
use tarnik_ast::WasmType;

fn build(source: &str) -> tarnik_ast::WatModule {
    let input: TokenStream = source.parse().expect("tokens");
    let (names, program) = compile(input).unwrap_or_else(|(_, message)| panic!("{message}"));
    let mut module = tarnik_ast::WatModule::new();
    tarnik_ast::dsl::build(&mut module, &names, &program);
    module
}

/// The printed body of function `name`, one unindented instruction per line.
fn body(module: &tarnik_ast::WatModule, name: &str) -> String {
    let function = module.get_function(name).unwrap_or_else(|| panic!("no function {name}"));
    let text: String = function.body.borrow().iter().map(|i| i.to_string()).collect();
    let mut lines = String::new();
    for line in text.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")) {
        if !line.is_empty() {
            lines.push_str(&line);
            lines.push('\n');
        }
    }
    lines
}

/// The body of `f` in a program with the given declarations and body.
fn lower(declarations: &str, signature: &str, statements: &str) -> String {
    let module = build(&format!("{declarations}\nfn f{signature} {{ {statements} }}"));
    body(&module, "f")
}

fn error(source: &str) -> String {
    let input: TokenStream = source.parse().expect("tokens");
    match compile(input) {
        Ok(_) => panic!("compiled"),
        Err((_, message)) => message,
    }
}

#[test]
fn lowers_a_small_program() {
    let module = build(
        r#"
        #[import("env", "log")]
        fn log(value: i32);
        #[export("memory")]
        memory!("memory", 1);
        type Exception = fn(anyref);
        tag!(Thrown, Exception);
        type Bytes = [mut i8];
        struct Point { x: mut f64, y: f64 }
        static ORIGIN: Point = Point { y: 0.0, x: 1 as f64 };
        static mut count: i32 = 0;
        #[export("area")]
        fn area(p: Point, scale: f64) -> f64 {
            let total: f64 = p.x * p.y;
            count += 1;
            if count > 2 && scale != 0.0 { return total * scale; }
            while count < 10 {
                count = count + 1;
                if count == 5 { break; }
            }
            log(data!("hi"));
            return total;
        }
        "#,
    );
    let text = module.to_string();
    assert!(text.contains(r#"(import "env" "log" (func $log (param i32)))"#), "{text}");
    assert!(text.contains("(export \"area\" (func $area))"), "{text}");
    assert!(text.contains("(field $x (mut f64))"), "{text}");
    let area = module.get_function("area").unwrap();
    assert_eq!(area.locals.keys().map(|n| n.as_str()).collect::<Vec<_>>(), ["$total"]);
    let body = body(&module, "area");
    assert!(body.starts_with("local.get $p\nstruct.get $Point $x\nlocal.get $p\nstruct.get $Point $y\nf64.mul\n"), "{body}");
    // Binary operands have no expected type: 0.0 is f32, widened to f64.
    assert!(body.contains("f32.const 0\nf64.promote_f32\nf64.ne\ni32.and\n"), "{body}");
    assert!(body.contains("block $block-label\n"), "{body}");
    // "hi" is placed as UTF-16 and passed as its offset.
    assert!(body.contains("i32.const 100\ncall $log\n"), "{body}");
    // Struct literals are compiled in definition order, with field types.
    let init: String = module.globals["$ORIGIN"].init.iter().map(|i| i.to_string()).collect();
    assert_eq!(init, "f64.const 1\nf64.const 0\nstruct.new $Point\n");
    let WasmType::Struct(fields) = module.get_type_by_name("$Point").unwrap() else { panic!() };
    assert_eq!(fields[0].name.as_deref(), Some("x"));
}

#[test]
fn filtered_bodies_keep_signatures_and_data() {
    let source = r#"
        fn skipped(a: i32) -> i32 { let b: i32 = data!("skipped"); return b + a; }
        fn kept() -> i32 { return data!("kept") + data!("skipped") + data!("kept"); }
    "#;
    let module = tarnik_ast::with_body_filter(|name| name == "kept", || build(source));
    let skipped = module.get_function("skipped").unwrap();
    assert_eq!(skipped.params.len(), 1);
    assert_eq!(skipped.results, [WasmType::I32]);
    assert!(skipped.locals.is_empty() && skipped.body.borrow().is_empty());
    // A skipped body's data is still placed, so every text has the address
    // it has in the full module.
    let full = build(source);
    assert_eq!(module.data, full.data);
    assert_eq!(body(&module, "kept"), body(&full, "kept"));
    assert_eq!(
        body(&full, "kept"),
        "i32.const 116\ni32.const 100\ni32.add\ni32.const 116\ni32.add\nreturn\n"
    );
}

#[test]
fn literals_take_the_expected_type() {
    assert_eq!(
        lower("", "(a: i64, b: f64)", "a = 1; b = 2; let c: f32 = 3; g(4); h(1.5);"),
        "i64.const 1\nlocal.set $a\nf64.const 2\nlocal.set $b\nf32.const 3\nlocal.set $c\n\
         i32.const 4\ncall $g\nf32.const 1.5\ncall $h\n"
    );
    assert_eq!(lower("", "() -> i31ref", "return 7i31;"), "i32.const 7\nref.i31\nreturn\n");
    assert_eq!(
        lower("", "(a: i64)", "a = a + 1; let n: i32 = -a as i32;"),
        "local.get $a\ni32.const 1\ni64.extend_i32_s\ni64.add\nlocal.set $a\n\
         local.get $a\ni64.const -1\ni64.mul\ni32.wrap_i64\nlocal.set $n\n"
    );
}

#[test]
fn strings_are_byte_arrays() {
    assert_eq!(
        lower("type StringBytes = [mut i8];", "() -> StringBytes", r#"return "ab";"#),
        "i32.const 97\ni32.const 98\narray.new_fixed $StringBytes 2\nreturn\n"
    );
}

#[test]
fn null_and_casts() {
    let declarations = "struct Box { value: i32 }";
    assert_eq!(
        lower(declarations, "(a: anyref) -> i32", "let b: Box = a as Box; let c: Nullable<Box> = null; return b.value;"),
        "local.get $a\nref.cast (ref $Box)\nlocal.set $b\nref.null $Box\nlocal.set $c\n\
         local.get $b\nstruct.get $Box $value\nreturn\n"
    );
    // A null cast to a reference type is a typed null; a cast to the same
    // type is nothing.
    assert_eq!(
        lower(declarations, "(b: Box)", "let c: anyref = null as Box; let d: Box = b as Box;"),
        "ref.null any\ndrop\nref.null $Box\nlocal.set $c\nlocal.get $b\nlocal.set $d\n"
    );
}

#[test]
fn globals_shadow_locals() {
    assert_eq!(lower("static mut x: i32 = 0;", "(x: i32) -> i32", "return x;"), "global.get $x\nreturn\n");
}

#[test]
fn while_loops_and_breaks() {
    assert_eq!(
        lower("", "(n: i32)", "while n > 0 && n != 5 { n -= 1; if n == 3 { continue; } break; }"),
        "block $block-label\nloop $loop-label\n\
         local.get $n\ni32.const 0\ni32.gt_s\nlocal.get $n\ni32.const 5\ni32.ne\ni32.and\n\
         i32.eqz\nbr_if $block-label\n\
         local.get $n\ni32.const 1\ni32.sub\nlocal.set $n\n\
         local.get $n\ni32.const 3\ni32.eq\nif\nbr $loop-label\nend\n\
         br $block-label\nbr $loop-label\nend\nend\n"
    );
}

#[test]
fn logical_operators() {
    let declarations = "fn g() -> i32 { return 1; }";
    // A simple right side is evaluated unconditionally; non-boolean
    // operands are normalized.
    assert_eq!(
        lower(declarations, "(a: i32, b: i32) -> i32", "return a && b < 2;"),
        "local.get $a\ni32.const 0\ni32.ne\nlocal.get $b\ni32.const 2\ni32.lt_s\ni32.and\nreturn\n"
    );
    assert_eq!(
        lower(declarations, "(a: i32, b: i32) -> i32", "return a || b;"),
        "local.get $a\nlocal.get $b\ni32.or\ni32.const 0\ni32.ne\nreturn\n"
    );
    // A call is not simple: it runs only when needed.
    assert_eq!(
        lower(declarations, "(a: i32) -> i32", "return a < 1 || g();"),
        "local.get $a\ni32.const 1\ni32.lt_s\nlocal.tee $logical-result\ni32.eqz\nif\n\
         call $g\ni32.const 0\ni32.ne\nlocal.set $logical-result\nend\n\
         local.get $logical-result\nreturn\n"
    );
    // Division can trap, so it is not simple either.
    let guarded = lower("", "(a: i32, b: i32) -> i32", "return b != 0 && a / b > 1;");
    assert!(guarded.contains("local.tee $logical-result\nif\n"), "{guarded}");
}

#[test]
fn simple_operands_are_shallow() {
    let deep = lower("", "(a: i32) -> i32", "return a > 0 && ((a + 1) * 2 - 3) * 4 > 5;");
    assert!(deep.contains("local.tee $logical-result"), "{deep}");
    let shallow = lower("", "(a: i32) -> i32", "return a > 0 && (a + 1) * 2 > 5;");
    assert!(!shallow.contains("$logical-result"), "{shallow}");
}

#[test]
fn conditions_nest_at_calls() {
    assert_eq!(
        lower("fn g() -> i32 { return 1; }", "(a: i32)", "if a > 0 && g() == 1 && a < 9 { a = 0; }"),
        "local.get $a\ni32.const 0\ni32.gt_s\nif\n\
         call $g\ni32.const 1\ni32.eq\nlocal.get $a\ni32.const 9\ni32.lt_s\ni32.and\nif\n\
         i32.const 0\nlocal.set $a\nend\nend\n"
    );
}

#[test]
fn i31ref_operands() {
    assert_eq!(
        lower("", "(a: i31ref, b: i31ref) -> i32", "return a < b;"),
        "local.get $a\ni31.get_s\nlocal.get $b\ni31.get_s\ni32.lt_s\nreturn\n"
    );
    assert_eq!(lower("", "(a: i31ref) -> i31ref", "return !a;"), "local.get $a\ni31.get_s\ni32.eqz\nref.i31\nreturn\n");
}

#[test]
fn calls_through_references() {
    assert_eq!(
        lower("type Callback = fn(i32) -> i32;", "(callback: Callback) -> i32", "return callback(2);"),
        "i32.const 2\nlocal.get $callback\ncall_ref $Callback\nreturn\n"
    );
}

#[test]
fn arrays_and_memory() {
    let declarations = "type Bytes = [mut i8]; type Words = [mut i32]; memory!(\"memory\", 1);";
    assert_eq!(
        lower(declarations, "(b: Bytes, w: Words) -> i32", "w[0] = b[1]; return w[0];"),
        "local.get $w\ni32.const 0\nlocal.get $b\ni32.const 1\narray.get_u $Bytes\narray.set $Words\n\
         local.get $w\ni32.const 0\narray.get $Words\nreturn\n"
    );
    assert_eq!(
        lower(
            declarations,
            "(b: Bytes, w: Words)",
            "array_copy(Bytes, Bytes, b, 0, b, 1, 2); array_fill(Words, w, 0, 7, 3);"
        ),
        "local.get $b\ni32.const 0\nlocal.get $b\ni32.const 1\ni32.const 2\narray.copy $Bytes $Bytes\n\
         local.get $w\ni32.const 0\ni32.const 7\ni32.const 3\narray.fill $Words\n"
    );
    assert_eq!(
        lower(declarations, "(p: i32) -> i32", "memory::<u16>[p] = 1; return memory[p];"),
        "local.get $p\ni32.const 1\ni32.store16 $memory\nlocal.get $p\ni32.load $memory\nreturn\n"
    );
}

#[test]
fn try_catch_binds_the_payload() {
    let text = lower(
        "type Exception = fn(anyref); tag!(Thrown, Exception); fn g() {}",
        "() -> anyref",
        "try { g(); } catch(Thrown, e: anyref) { return e; } return null;",
    );
    assert!(text.starts_with("try\ncall $g\n"), "{text}");
    assert!(text.contains("catch $Thrown\nlocal.set $e\nlocal.get $e\nreturn\n"), "{text}");
    assert!(text.ends_with("ref.null any\nreturn\n"), "{text}");
}

#[test]
fn errors_name_the_problem() {
    assert!(error("fn f() -> i32 { return missing; }").contains("missing"));
    assert!(error("fn f() { missing = 1; }").contains("missing"));
}

/// The encoder's opcode tables are the decoder's, and every operand-free
/// and memory instruction round-trips to its listed text.
#[test]
fn encoder_and_decoder_agree_on_opcodes() {
    use crate::encode::{Encoder, MEMORY_OPS, SIMPLE_OPS};
    use crate::lower::{Instr, Lowered, LoweredFunction};
    assert_eq!(SIMPLE_OPS, tarnik_ast::dsl::SIMPLE_OPS);
    assert_eq!(MEMORY_OPS, tarnik_ast::dsl::MEMORY_OPS);
    assert!(SIMPLE_OPS.len() + MEMORY_OPS.len() <= usize::from(tarnik_ast::dsl::op::BASE));
    let mut code: Vec<Instr> = SIMPLE_OPS.iter().map(|op| Instr::Simple(op)).collect();
    code.extend(MEMORY_OPS.iter().map(|op| Instr::Memory(op, None)));
    let function = LoweredFunction { name: "f".into(), params: vec![], result: None, locals: vec![], body: code };
    let mut encoder = Encoder::new();
    let program = encoder.program(&[Lowered::Function(function)]);
    let mut module = tarnik_ast::WatModule::new();
    tarnik_ast::dsl::build(&mut module, &encoder.names(), &program);
    let expected: String = SIMPLE_OPS.iter().chain(MEMORY_OPS).map(|op| format!("{op}\n")).collect();
    assert_eq!(body(&module, "f"), expected);
}
