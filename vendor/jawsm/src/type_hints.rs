//! Checked TypeScript facts about a function, supplied by the host compiler.
//!
//! These are hints, not proofs: a value can disagree with its static type
//! (`any`, assertions, calls from untyped code). Passes that use them guard
//! every fact at run time and keep the generic code for values that fail.

/// A static type the backend can test for cheaply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    /// A JS Number (`number`, number literals, numeric enums).
    Number,
    /// A typed array whose elements are Numbers: `Int8Array` through
    /// `Float64Array` (not the BigInt kinds). Its element reads yield a
    /// Number or `undefined` and run no user code.
    NumberElements,
    /// Runtime parameter feedback only (never from TypeScript types): the
    /// parameter only held values of one non-numeric kind.
    Value(ValueKind),
    /// Runtime parameter feedback only: the parameter held values of one
    /// non-numeric kind, and sometimes `null` or `undefined`.
    ValueOrNullish(ValueKind),
}

/// A non-numeric value kind that runtime parameter feedback observed. Each
/// is a store-independent Wasm-GC representation test, never an object
/// shape: shape ids are not portable across Stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueKind {
    /// A JS Boolean (`i31` 0 or 1).
    Boolean,
    /// A string (`$String` or `$StaticString`).
    String,
    /// An Array (`$Array`).
    Array,
    /// An ordinary object (`$Object`, typed arrays and other exotic
    /// objects included): never null or undefined, always truthy.
    Object,
    /// A function (`$Function`).
    Function,
}

/// The facts for one function with a body, in the order of its emitted
/// parameter list (TypeScript's `this` parameter is not emitted).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FunctionHint {
    /// Emitted parameter names; `None` for patterns. Hints are matched to the
    /// parsed JavaScript by these names, so a mismatch only loses the hint.
    pub parameters: Vec<Option<String>>,
    /// The static type of each parameter, when it is a testable fact.
    pub facts: Vec<Option<Fact>>,
    /// The declared or inferred return type.
    pub returns: Option<Fact>,
    /// A class constructor: it may only run through `new`.
    pub constructor: bool,
    /// The name callers use: the declared name, or the variable or
    /// property it initializes. Typed calls are tried for these names.
    pub name: Option<String>,
    /// The body's top-level `const` declarations with a testable type, in
    /// source order (a snapshot such as `const data = this.data`).
    pub locals: Vec<(String, Fact)>,
    /// Derived from runtime parameter feedback rather than TypeScript types:
    /// specialize only this function and do not expand unhinted neighbors.
    pub speculative: bool,
}
