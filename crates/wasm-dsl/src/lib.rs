//! `wasm!`: Offscript's Wasm GC runtime language.
//!
//! The macro takes a Rust-like program of imports, memories, tags, types,
//! globals and functions, type checks it and lowers it to Wasm instructions
//! while the crate compiles. It expands to an expression that builds a
//! `tarnik_ast::WatModule` (the `offscript-wasm-ir` crate, under that name)
//! from the compiled program: a name table and an item stream, two byte
//! strings that `tarnik_ast::dsl::build` decodes. Large programs thus cost
//! rustc two constants, and the runtime only the IR it builds.
//!
//! # Language
//!
//! Items, in any order (each name is visible everywhere):
//!
//! ```text
//! #[import("module", "field")] fn name(a: i32) -> anyref;
//! #[export("memory")] memory!("memory", 1);
//! type Bytes = [mut i8];                 // arrays: [T] or [mut T]
//! type Callback = fn(anyref) -> i32;     // function types
//! struct Point { x: mut f64, y: f64 }    // fields: [mut] type
//! rec! { struct List { next: Nullable<List> } }
//! tag!(Exception, ExceptionType);        // ExceptionType = fn(anyref)
//! static LIMIT: i32 = 10;
//! static mut current: anyref = null;
//! #[export("run")] fn run(x: i32) -> i32 { ... }
//! ```
//!
//! Types are `i32`, `i64`, `f32`, `f64`, `i8`, `i16` (storage only),
//! `i31ref`, `anyref`, `null`, a declared type name (a non-null reference)
//! and `Nullable<Name>`.
//!
//! Statements: `let [mut] x: T [= e];`, assignment (also `+=` and the other
//! compound forms) to locals, globals, `s.field`, `a[i]` and
//! `memory::<i32|i8|u16>[address]`, `if`/`else if`/`else`, `while` with
//! `break`/`continue`, `return [e];`, `try { } catch(Tag, x: T) { }`, and
//! expression statements (a discarded value is dropped).
//!
//! Expressions follow Rust's precedence: literals (`1`, `1.5`, `'c'`,
//! `"text"` as a `StringBytes` array, `0i31`, `null`), names (globals
//! shadow locals; functions are `ref.func`), calls (a local of a function
//! type is called with `call_ref`), `s.field`, `a[i]` (`i8`/`i16` elements
//! read unsigned), `memory::<i32|i8|u16>[address]` and `memory[address]`
//! (an `i32`), `Name { field: e }`, `[a, b]` and `[v; n]` (typed by their
//! context), `e as T` (numeric conversions, `i31ref` boxing and reference
//! casts; a cast to the operand's own type is nothing, and `null as T` a
//! typed null), unary `!` and `-`, the binary operators (signed integer
//! forms; `==` on references is `ref.eq`; `i31ref` operands are unboxed),
//! `&&` and `||`, `f64::NAN`/`INFINITY`/`NEG_INFINITY`, the builtins
//! `array_copy(Dst, Src, dst, dst_offset, src, src_offset, n)` and
//! `array_fill(T, array, offset, value, n)`, and the intrinsics
//! `ref_test!(e, T)`, `data!("text")` (the offset of the text's UTF-16
//! data), `len!(a)`, `throw!(Tag, e)`, `floor!`, `trunc!`, `f32_to_bits!`,
//! `f32_from_bits!`, `f64_to_bits!` and `f64_from_bits!`.
//!
//! Literals and `null` take the type their context expects: a parameter, a
//! declared local, global or field, an element, a return type, or the
//! context of a cast. Operands of arithmetic and comparisons have no
//! expected type; a narrower numeric operand is widened to the other's type
//! (an unsuffixed float literal is `f32`).
//!
//! `while` loops are a `$block-label` block around a `$loop-label` loop.
//! The right side of `&&` and `||` is evaluated unconditionally when it is
//! simple: free of effects (names, literals, operators, numeric casts,
//! `ref_test!` against `null` or `i31ref`, intrinsics and `data!`), at most
//! four levels deep (parentheses and casts do not count, `&&` and `||`
//! count twice), and free of trapping division, remainder and float
//! truncation. Otherwise it runs only when the left side does not decide
//! the result, through an `i32` local named `$logical-result`, or, as an
//! `if` condition without `else`, with nested `if`s.
//!
//! Every function's signature and export are always registered; its locals
//! and body only when `tarnik_ast::keep_body` accepts its name (see
//! `tarnik_ast::with_body_filter`).

use proc_macro2::{Literal, Span, TokenStream};

mod ast;
mod encode;
mod lower;
mod parse;

/// Compile a program to its name table and item stream.
fn compile(input: TokenStream) -> Result<(Vec<u8>, Vec<u8>), (Span, String)> {
    let tokens = parse::tokens(input);
    let items = parse::Parser::new(&tokens)
        .items()
        .map_err(|error| (error.span, error.message))?;
    let lowered = lower::lower(items).map_err(|lower::Error(message)| (Span::call_site(), message))?;
    let mut encoder = encode::Encoder::new();
    let program = encoder.program(&lowered);
    Ok((encoder.names(), program))
}

fn expand(input: TokenStream) -> TokenStream {
    match compile(input) {
        Ok((names, program)) => {
            let names = Literal::byte_string(&names);
            let program = Literal::byte_string(&program);
            format!(
                "{{ let mut module = ::tarnik_ast::WatModule::new(); \
                 ::tarnik_ast::dsl::build(&mut module, {names}, {program}); module }}"
            )
            .parse()
            .expect("wasm!: expansion")
        }
        Err((span, message)) => {
            let message = Literal::string(&format!("wasm!: {message}"));
            let mut error: TokenStream = format!("::core::compile_error!({message})").parse().unwrap();
            error = error
                .into_iter()
                .map(|mut tree| {
                    tree.set_span(span);
                    tree
                })
                .collect();
            error
        }
    }
}

/// Compile a runtime program; see the crate documentation.
#[proc_macro]
pub fn wasm(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    expand(input.into()).into()
}

#[cfg(test)]
mod tests;
