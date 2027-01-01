use offscript_interner::{Interner, Sym};
use std::{
    collections::{hash_map::Entry, HashMap, HashSet},
};
use tarnik_ast::{
    Global, InstructionsList, Nullable, Signature, WasmType, WatFunction, WatInstruction as W,
    WatModule,
};
use utf16string::{LittleEndian, WString};
use velcro::vec;

fn expand_derived_field_markers(instructions: &mut InstructionsList, initialization: &[W]) {
    let mut index = 0;
    while index < instructions.len() {
        match instructions[index].clone() {
            W::Call(name) if name == "$fs_derived_field_init_marker" => {
                instructions.splice(index..=index, initialization.iter().cloned());
                index += initialization.len();
            }
            W::Block {
                instructions: nested,
                ..
            }
            | W::Loop {
                instructions: nested,
                ..
            } => {
                expand_derived_field_markers(&mut nested.borrow_mut(), initialization);
                index += 1;
            }
            W::If { then, r#else } => {
                expand_derived_field_markers(&mut then.borrow_mut(), initialization);
                if let Some(otherwise) = r#else {
                    expand_derived_field_markers(&mut otherwise.borrow_mut(), initialization);
                }
                index += 1;
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                expand_derived_field_markers(&mut try_block.borrow_mut(), initialization);
                for (_, block) in catches {
                    expand_derived_field_markers(&mut block.borrow_mut(), initialization);
                }
                if let Some(block) = catch_all {
                    expand_derived_field_markers(&mut block.borrow_mut(), initialization);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
}

// Field initializers resolve names in their own class-side environment, never
// in the constructor's parameters/vars. Rebind only this instruction tree;
// nested function definitions already take the scope their creation captures.
fn rebind_field_scope(instructions: &mut InstructionsList, scope: &str) -> bool {
    let mut used = false;
    for instruction in instructions {
        match instruction {
            W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) if name == "$scope" => {
                *name = scope.into(); used = true;
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                used |= rebind_field_scope(&mut instructions.borrow_mut(), scope);
            }
            W::If { then, r#else } => {
                used |= rebind_field_scope(&mut then.borrow_mut(), scope);
                if let Some(otherwise) = r#else { used |= rebind_field_scope(&mut otherwise.borrow_mut(), scope); }
            }
            W::Try { try_block, catches, catch_all } => {
                used |= rebind_field_scope(&mut try_block.borrow_mut(), scope);
                for (_, block) in catches { used |= rebind_field_scope(&mut block.borrow_mut(), scope); }
                if let Some(block) = catch_all { used |= rebind_field_scope(&mut block.borrow_mut(), scope); }
            }
            _ => {}
        }
    }
    used
}

/// Append one class's private names, in slot order, to the list that eval
/// code gets from its caller: a name per line, outermost class first, with an
/// empty line between classes. Identifier spellings hold no line terminator.
/// A class without private names has no environment, and adds nothing.
pub fn push_private_frame(text: &mut String, names: impl Iterator<Item = impl std::fmt::Display>) {
    use std::fmt::Write as _;
    for (slot, name) in names.enumerate() {
        if !text.is_empty() { text.push_str(if slot == 0 { "\n\n" } else { "\n" }); }
        write!(text, "{name}").unwrap();
    }
}

/// The classes of `push_private_frame`'s text, innermost first, each with its
/// names in slot order.
pub fn private_frames(text: &str) -> impl Iterator<Item = impl Iterator<Item = &str>> {
    text.rsplit("\n\n").filter(|frame| !frame.is_empty()).map(|frame| frame.split('\n'))
}

/// Read the this binding back from the constructor's cell, where an arrow
/// function's super() call stores it.
fn derived_cell_refresh() -> InstructionsList {
    vec![
        W::local_get("$__fs_derived_this_cell"),
        W::ref_cast(WasmType::r#ref("$JSArgs")),
        W::local_get("$this"),
        W::call("$fs_derived_cell_this"),
        W::local_set("$this"),
        W::local_get("$__fs_derived_this_cell"),
        W::ref_cast(WasmType::r#ref("$JSArgs")),
        W::local_get("$__fs_derived_this_initialized"),
        W::call("$fs_derived_cell_initialized"),
        W::local_set("$__fs_derived_this_initialized"),
    ]
}

fn validate_derived_constructor_returns(instructions: &mut InstructionsList, super_cell: bool) {
    let mut index = 0;
    while index < instructions.len() {
        match instructions[index].clone() {
            W::Return => {
                let mut check = vec![W::local_set("$__fs_derived_return_value")];
                if super_cell {
                    check.extend(derived_cell_refresh());
                }
                check.extend([
                    W::local_get("$__fs_derived_return_value"),
                    W::local_get("$this"),
                    W::local_get("$__fs_derived_this_initialized"),
                    W::local_get("$meta"),
                    W::call("$fs_derived_constructor_return"),
                    W::Return,
                ]);
                let length = check.len();
                instructions.splice(index..=index, check);
                index += length;
            }
            W::Block {
                instructions: nested,
                ..
            }
            | W::Loop {
                instructions: nested,
                ..
            } => {
                validate_derived_constructor_returns(&mut nested.borrow_mut(), super_cell);
                index += 1;
            }
            W::If { then, r#else } => {
                validate_derived_constructor_returns(&mut then.borrow_mut(), super_cell);
                if let Some(otherwise) = r#else {
                    validate_derived_constructor_returns(&mut otherwise.borrow_mut(), super_cell);
                }
                index += 1;
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                validate_derived_constructor_returns(&mut try_block.borrow_mut(), super_cell);
                for (_, block) in catches {
                    validate_derived_constructor_returns(&mut block.borrow_mut(), super_cell);
                }
                if let Some(block) = catch_all {
                    validate_derived_constructor_returns(&mut block.borrow_mut(), super_cell);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
}

pub mod async_functions_transformer;
mod finally;
mod function_source;
pub use function_source::{ShownSource, SourceTable, resolve as resolve_function_sources,
    resolve_lazy as resolve_lazy_function_sources, resolve_placed as resolve_function_sources_placed, script_identity};
/// Placement of function source descriptors at an earlier version's addresses.
pub mod source_placement {
    pub use crate::function_source::{Position, Span};
    pub use crate::function_source::{Placed, Placement};
}
pub mod await_keyword_transformer;
pub mod generator_functions_transformer;
pub mod hoisting_transformer;
pub mod intrinsics;
pub mod lazy;
pub mod oxc;
mod oxc_classes;
pub mod object_environments;
pub mod tail_call_transformer;
pub mod type_hints;
pub(crate) mod test_helpers;
pub mod wasm;
pub(crate) mod wat_converter;

// Translation-only marker: a bare `var x;` declares a binding but must not
// assign undefined at its source position. Hoisting removes this bit.
pub(crate) const VAR_WITHOUT_INITIALIZER: i32 = 4 | 32;
const PRIVATE_INSTANCE_FIELD: i32 = 1;
const PRIVATE_STATIC_FIELD: i32 = 2;
const PRIVATE_INSTANCE_METHOD: i32 = 3;
const PRIVATE_STATIC_METHOD: i32 = 4;
const PRIVATE_INSTANCE_ACCESSOR: i32 = 5;
const PRIVATE_STATIC_ACCESSOR: i32 = 6;

fn async_iterator_close(iterator: &str, scratch: &str, kind: &str, await_used: &W, await_dropped: &W) -> InstructionsList {
    let call_return = vec![
        W::local_get(iterator), W::call("$fs_async_iterator_return"), W::local_tee(scratch),
        W::call("$fs_async_iterator_has_result"),
    ];
    let quiet = W::r#try(
        vec![
            ..call_return.clone(),
            W::r#if(vec![W::local_get(scratch), W::ref_null_any(), W::local_set(scratch), await_dropped.clone()], None),
        ],
        vec![("$JSException".into(), vec![W::Drop])],
        None,
    );
    let checked = vec![
        ..call_return,
        W::r#if(
            vec![
                W::local_get(scratch), W::ref_null_any(), W::local_set(scratch), await_used.clone(),
                W::call("$fs_async_iterator_result"), W::Drop,
            ],
            None,
        ),
    ];
    vec![
        W::local_get(kind), W::i32_const(2), W::I32Eq,
        W::r#if(vec![quiet], Some(checked)),
        W::ref_null_any(), W::local_set(scratch),
        W::ref_null_any(), W::local_set(iterator),
    ]
}

fn lower_async_resource_scope_disposal(
    function: &mut WatFunction,
    stack: &str,
    completion_kind: &str,
    completion_value: &str,
    await_dropped: W,
) -> InstructionsList {
    let cursor = function.add_local("$async_dispose_cursor", WasmType::Anyref);
    let done_label = format!("{cursor}_done");
    let loop_label = format!("{cursor}_loop");
    let next = function.add_local("$async_dispose_next", WasmType::Anyref);
    let awaited = function.add_local("$async_dispose_awaited", WasmType::Anyref);
    let caught = function.add_local("$async_dispose_caught", WasmType::Anyref);
    let exception = function.add_local("$async_dispose_exception", WasmType::Anyref);
    let error = function.add_local("$async_dispose_error", WasmType::Anyref);
    let has_error = function.add_local("$async_dispose_has_error", WasmType::I32);
    let has_disposal_error = function.add_local("$async_dispose_has_disposal_error", WasmType::I32);
    let needs_await = function.add_local("$async_dispose_needs_await", WasmType::I32);
    let has_awaited = function.add_local("$async_dispose_has_awaited", WasmType::I32);

    let record_error = |err: &str| -> InstructionsList {
        vec![
            W::local_get(&has_error),
            W::r#if(
                vec![
                    W::local_get(err),
                    W::local_get(&error),
                    W::call("$fs_async_resource_scope_suppressed_error"),
                    W::local_set(&error),
                ],
                Some(vec![W::local_get(err), W::local_set(&error)]),
            ),
            W::i32_const(1),
            W::local_set(&has_error),
            W::i32_const(1),
            W::local_set(&has_disposal_error),
        ]
    };

    // Each resource is processed in the caller's async continuation. The
    // transformer turns every await below into a continuation split, avoiding
    // an inner disposal Promise followed by a second await in this function.
    let mut loop_body = vec![
        W::local_get(&cursor),
        W::RefTest(WasmType::NullRef),
        W::br_if(done_label.as_str()),
        W::local_get(&cursor),
        W::call("$fs_async_resource_next"),
        W::local_set(&next),
        W::local_get(&cursor),
        W::call("$fs_async_resource_is_nullish"),
        W::r#if(
            vec![
                W::i32_const(1),
                W::local_set(&needs_await),
                W::local_get(&next),
                W::local_set(&cursor),
                W::br(loop_label.as_str()),
            ],
            None,
        ),
    ];

    // A deferred nullish await occurs before the next synchronous resource.
    // This Await(undefined) is itself in the enclosing function's state
    // machine; it does not count as an awaited async disposer.
    let sync_dispose = || -> InstructionsList {
        vec![
            W::local_get(&cursor),
            W::call("$fs_async_resource_call"),
            W::Drop,
        ]
    };
    let mut sync_action = vec![
        W::local_get(&cursor),
        W::call("$fs_async_resource_is_plain_sync"),
        W::r#if(
            vec![
                W::local_get(&needs_await),
                W::local_get(&has_awaited),
                W::I32Eqz,
                W::I32And,
                W::r#if(
                    vec![
                        W::i32_const(0),
                        W::local_set(&needs_await),
                        W::ref_null_any(),
                        await_dropped.clone(),
                    ],
                    None,
                ),
                W::r#try(
                    sync_dispose(),
                    vec![("$JSException".into(), {
                        let mut body = vec![W::local_set(&exception)];
                        body.extend(record_error(&exception));
                        body
                    })],
                    None,
                ),
                W::local_get(&next),
                W::local_set(&cursor),
                W::br(loop_label.as_str()),
            ],
            None,
        ),
    ];

    // The loop consumes ordinary `using` entries without awaiting. Async
    // entries and sync-fallback entries invoke synchronously, then suspend on
    // the returned value in this function.
    let mut asynchronous_entry = vec![
        W::local_get(&cursor),
        W::call("$fs_async_resource_call"),
        W::local_set(&awaited),
    ];
    let await_result = vec![
        W::i32_const(1),
        W::local_set(&has_awaited),
        W::i32_const(0),
        W::local_set(&needs_await),
        W::local_get(&awaited),
        await_dropped.clone(),
        W::local_get(&next),
        W::local_set(&cursor),
        W::br(loop_label.as_str()),
    ];
    asynchronous_entry.push(W::r#try(
        await_result,
        vec![("$JSException".into(), {
            let mut caught_error = vec![W::local_set(&caught)];
            caught_error.extend(record_error(&caught));
            caught_error.extend([
                W::local_get(&next),
                W::local_set(&cursor),
                W::br(loop_label.as_str()),
            ]);
            caught_error
        })],
        None,
    ));

    // If invocation itself throws, async-from-sync fallback converts that
    // throw into a rejected Promise and awaits it; ordinary async methods
    // instead record the error and continue synchronously.
    loop_body.extend(sync_action);
    loop_body.push(W::r#try(
        asynchronous_entry,
        vec![("$JSException".into(), {
            let mut caught_error = vec![W::local_set(&caught)];
            caught_error.push(W::local_get(&cursor));
            caught_error.push(W::call("$fs_async_resource_is_sync"));
            caught_error.push(W::r#if(
                vec![
                    W::local_get(&caught),
                    W::call("$fs_async_resource_scope_rejected"),
                    W::local_set(&awaited),
                    W::r#try(
                        vec![W::local_get(&awaited), await_dropped.clone()],
                        vec![("$JSException".into(), {
                            let mut body = vec![W::local_set(&exception)];
                            body.extend(record_error(&exception));
                            body
                        })],
                        None,
                    ),
                    W::i32_const(1),
                    W::local_set(&has_awaited),
                    W::i32_const(0),
                    W::local_set(&needs_await),
                    W::local_get(&next),
                    W::local_set(&cursor),
                    W::br(loop_label.as_str()),
                ],
                Some({
                    let mut body = record_error(&caught);
                    body.extend([
                        W::local_get(&next),
                        W::local_set(&cursor),
                        W::br(loop_label.as_str()),
                    ]);
                    body
                }),
            ));
            caught_error
        })],
        None,
    ));

    let mut result = vec![
        W::local_get(stack),
        W::call("$fs_async_stack_begin"),
        W::local_set(&cursor),
        W::local_get(completion_value),
        W::local_set(&error),
        W::local_get(completion_kind),
        W::i32_const(2),
        W::I32Eq,
        W::local_set(&has_error),
        W::i32_const(0),
        W::local_set(&has_disposal_error),
        W::i32_const(0),
        W::local_set(&needs_await),
        W::i32_const(0),
        W::local_set(&has_awaited),
        W::block(
            done_label.as_str(),
            Signature::default(),
            vec![W::r#loop(loop_label.as_str(), loop_body)],
        ),
        W::local_get(&needs_await),
        W::local_get(&has_awaited),
        W::I32Eqz,
        W::I32And,
        W::r#if(vec![W::ref_null_any(), await_dropped], None),
        W::local_get(&has_disposal_error),
        W::r#if(vec![W::local_get(&error), W::throw("$JSException")], None),
    ];
    result
}

/// Unit globals through which direct eval code reaches its caller's context.
#[derive(Clone, Debug)]
pub struct EvalEnvironment {
    pub scope: String,
    pub var_scope: String,
    pub this: String,
    pub new_target: String,
    /// Whether the variable environment is the global one.
    pub global: bool,
    /// Whether the eval is in the parameter expressions of a function or
    /// arrow, where its var names may not be bound parameters.
    pub parameter_expressions: bool,
}

#[derive(Clone)]
struct TailSelfTarget {
    name: Option<Sym>,
    function: String,
    resource_depth: usize,
}

#[derive(Clone, Copy)]
pub enum VarType {
    Const,
    Let,
    Var,
    Param,
    Function,
}

impl VarType {
    pub fn to_i32(&self) -> i32 {
        match self {
            VarType::Const => 0b00000001,
            VarType::Let => 0b00000010,
            VarType::Var => 0b00000100,
            VarType::Param => 0b00001000,
            VarType::Function => 0b00010000,
        }
    }
}

fn drop_if_no_use(mut instructions: InstructionsList, will_use_return: bool) -> InstructionsList {
    if !will_use_return {
        instructions.push(W::Drop);
    }

    instructions
}

/// Renamed lexical keys (see `push_lexical_frame`) are
/// `RENAMED_TAG | seq` where `seq` is a per-translator monotonic counter in
/// `1..RENAMED_MAX_IDS`: above every data offset and below the runtime
/// interner's negative keys. The original name's data offset is recorded in
/// `WasmTranslator::localized_lexicals`.
/// Label prefix of the block around a class self-reference read
/// (`oxc::Metadata::class_self`); src/class_self.rs rewrites or unwraps it.
pub const CLASS_SELF_PREFIX: &str = "$fs_class_self_";
/// The local the class self-reference block leaves its value in.
pub const CLASS_SELF_LOCAL: &str = "$fs_class_self";
pub const RENAMED_TAG: i32 = 1 << 30;
pub const RENAMED_ORIGINAL_BITS: u32 = 21;
pub const RENAMED_ORIGINAL_MASK: i32 = (1 << RENAMED_ORIGINAL_BITS) - 1;
pub(crate) const RENAMED_MAX_IDS: u32 = 1 << 29;

/// Lexical renaming state of one function boundary.
struct LexicalFunction {
    /// Frame-stack depth at entry, where name lookups stop.
    depth: usize,
    /// Whether bindings inside it may be renamed.
    allow_renames: bool,
}

/// Function bodies with at least this many instructions keep each top-level
/// statement in a block labelled [`SPLIT_BLOCK_LABEL`].
pub const SPLIT_BODY_INSTRUCTIONS: usize = 20_000;

/// The label of a statement block in a large function body.
pub const SPLIT_BLOCK_LABEL: &str = "$fs_split";

/// Object and array literals of at least this many values that are all
/// data evaluate from those values encoded at compile time
/// (`WasmTranslator::data_literal`).
pub const DATA_LITERAL_VALUES: usize = 256;

/// The deepest nesting of such a literal.
pub const DATA_LITERAL_DEPTH: usize = 64;

/// The kinds of a data literal's encoded values (`$fs_data_literal`), in the
/// low 3 bits of a value's first word.
mod data_kind {
    pub const NULL: u32 = 0;
    pub const FALSE: u32 = 1;
    pub const TRUE: u32 = 2;
    /// An integer of 29 bits, in the word's upper bits.
    pub const SMALL_INTEGER: u32 = 3;
    /// A double in the next two words.
    pub const NUMBER: u32 = 4;
    /// That many UTF-16 units next, padded to a word.
    pub const STRING: u32 = 5;
    /// That many values next.
    pub const ARRAY: u32 = 6;
    /// That many members next: key offset, UTF-16 length, then value. Bit 0
    /// of a key offset requests string-key definition instead of a name;
    /// bit 1 marks the index of a unit name in the unit's key table
    /// (shifted left by 2), whose word holds the key.
    pub const OBJECT: u32 = 7;
}

/// Counts, lengths and small integers fit a value's word above its kind.
const DATA_LITERAL_LIMIT: usize = 1 << 28;

fn push_data_word(out: &mut Vec<u8>, kind: u32, value: u32) {
    out.extend((value << 3 | kind).to_le_bytes());
}

fn push_data_number(out: &mut Vec<u8>, value: f64) {
    let small = value.fract() == 0.0
        && value.abs() < DATA_LITERAL_LIMIT as f64
        && !(value == 0.0 && value.is_sign_negative());
    if small {
        push_data_word(out, data_kind::SMALL_INTEGER, value as i32 as u32);
    } else {
        push_data_word(out, data_kind::NUMBER, 0);
        out.extend(value.to_bits().to_le_bytes());
    }
}

/// A direct call available only while lowering a trusted embedding prelude.
/// Numeric operands remain f64 until the ABI wrapper checks their range.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PreludeOperand { Value, Number, Handle }

pub struct PreludeCall {
    pub target: String,
    pub operands: Vec<PreludeOperand>,
    pub numeric_result: bool,
    pub i32_result: bool,
    /// A tuple field reader with an unboxed i32 Boolean result.
    pub bool_field: bool,
    pub direct_field: bool,
    /// Direct import accepting a checked i64 handle from a single JS operand.
    pub handle_import: Option<String>,
}

pub struct WasmTranslator {
    pub module: WatModule,
    pub function_stack: Vec<WatFunction>,
    /// Whether the function currently being translated can be suspended at
    /// `yield` or `await`, requiring constructor temporaries to be snapshot-safe.
    suspending_function_stack: Vec<bool>,
    pub interner: Interner,
    pub functions: tarnik_ast::OverlayMap<String>,
    pub init_code: Vec<String>,
    pub data_offset: i32,
    pub identifiers_map: HashMap<i32, i32>,
    /// Incremental REPL cells cannot promote newly seen property names:
    /// earlier cells may already hold the same text under map-local keys.
    pub data_literal_text_keys: bool,
    /// REPL-only raw key text, shared by symbol for this compilation. A
    /// fork gets a fresh interner and therefore starts with an empty cache.
    data_literal_text_offsets: HashMap<Sym, i32>,
    pub current_block_number: u32,
    next_label: u32,
    continue_targets: Vec<String>,
    break_targets: Vec<String>,
    labelled_break_targets: Vec<(Sym, String)>,
    labelled_continue_targets: Vec<(Sym, String)>,
    pending_loop_labels: Vec<Sym>,
    pub async_functions: Vec<String>,
    pub generator_functions: Vec<String>,
    pub async_generator_functions: Vec<String>,
    pub has_async_iteration: bool,
    /// The next function translated is a module wrapper: its prologue hands
    /// the module environment to the runtime (docs/modules.md).
    pub module_wrapper: bool,
    /// Translating module code: `import()` passes the module's key, read from
    /// the binding the wrapper declares; scripts pass undefined.
    pub module_code: bool,
    pub legacy_timers: bool,
    pub prelude_call: Option<fn(&str) -> Option<PreludeCall>>,
    pub prelude_call_error: Option<String>,
    /// Whether the program may create or run a RegExp, which links the
    /// regex engine. Offscript's feature analysis clears it for programs
    /// that provably cannot; it stays set wherever the analysis did not run.
    pub may_use_regexp: bool,
    /// Whether the program may call `String.prototype.normalize` or
    /// `localeCompare`, which links the Unicode normalizer; analysed and
    /// defaulted like `may_use_regexp`.
    pub may_use_normalizer: bool,
    /// Whether the program may reach `Temporal`, which lowers its prelude,
    /// installs its natives and links its engine (docs/temporal.md); analysed
    /// and defaulted like `may_use_regexp`.
    pub may_use_temporal: bool,
    /// Whether the program may reach Intl, which lowers its prelude,
    /// installs its natives and links its engine (docs/intl.md); analysed
    /// and defaulted like `may_use_regexp`.
    pub may_use_intl: bool,
    /// Whole-program optional platform roots; shared/opaque modules default to all.
    pub web_features: u64,
    pub function_name_counters: tarnik_ast::OverlayMap<u32>,
    /// Functions emitted from JS syntax (as opposed to runtime helpers).
    pub translated_functions: Vec<String>,
    /// Where the program's own functions start in `translated_functions`
    /// (the runtime's JavaScript preludes come first), when there is one.
    pub program_functions: Option<usize>,
    /// Additional ranges in `translated_functions` whose global accesses
    /// should use the same guarded binding records as the program.
    pub global_record_preludes: Vec<std::ops::Range<usize>>,
    /// The global lexical (`let`, `const`, `class`) names this script
    /// declares at its top level: its references to them keep the runtime's
    /// global reads (src/global_records.rs).
    pub global_lexical_names: std::collections::BTreeSet<i32>,
    /// A module's top-level bindings whose value never changes once
    /// initialized (no write, no redeclaration, not an import, no other
    /// binding of the name in the module, no direct eval), by key: every
    /// reference of the name in the module reads that binding
    /// (src/module_sites.rs keeps its value once read).
    pub module_constants: std::collections::BTreeSet<i32>,
    /// Exact OXC update/reset references to private numeric-only module vars.
    pub module_counters: HashMap<oxc_syntax::reference::ReferenceId, tarnik_ast::Name>,
    /// Read helpers for resolved module references, even when an unrelated scope
    /// shadows the binding name.
    pub module_reads: HashMap<oxc_syntax::reference::ReferenceId, &'static str>,
    /// References to top-level `const`s with a numeric constant initializer:
    /// the declaration's order among them, and its value. Only for functions
    /// with `module_symbols`, whose masks they fold into. A folded mask still
    /// checks that they are initialized (docs/symbol-flags.md).
    pub module_numbers: HashMap<oxc_syntax::reference::ReferenceId, (u32, f64)>,
    /// References to top-level `const`s initialized by `Symbol(...)` or
    /// `Symbol.for(...)`. This only selects sites: the helpers they call test
    /// the key and the receiver (docs/symbol-flags.md).
    pub module_symbols: HashSet<oxc_syntax::reference::ReferenceId>,
    /// The `SYMBOL_*` helpers those sites call, for src/symbol_flags.rs.
    pub module_symbol_helpers: u8,
    /// Read helpers and disposable value globals of private eager module bindings.
    pub module_vars: std::collections::BTreeMap<i32, (String, String)>,
    /// Those of `global_lexical_names` declared `const`: once initialized,
    /// their value never changes (src/global_records.rs caches it).
    pub global_const_names: std::collections::BTreeSet<i32>,
    /// Host-supplied type hints keyed by the address of a parsed function
    /// body; translation records each matched function under its Wasm name
    /// in `translated_function_hints`.
    pub function_hints: HashMap<usize, type_hints::FunctionHint>,
    pub translated_function_hints: HashMap<String, type_hints::FunctionHint>,
    /// Hinted functions whose code is strict.
    pub strict_hinted_functions: HashSet<String>,
    /// Opt in only for the generic compiler with binding optimization enabled.
    pub optimize_argument_forwarding: bool,
    /// Rename non-escaping lexical bindings (see `lexicals_localizable`)
    /// and lower their blocks and loops without environments. Requires the
    /// binding optimizer, which keeps them in Wasm locals.
    pub localize_lexicals: bool,
    /// Async functions are lowered by the native coroutine split, which
    /// keeps their Wasm locals in the frame across awaits, so their lexical
    /// bindings may be renamed too.
    pub native_async_locals: bool,
    /// Renamed binding key -> original key, for the binding optimizer and
    /// error messages.
    pub localized_lexicals: std::collections::BTreeMap<i32, i32>,
    /// Next synthetic sequence number for renamed lexical keys (`1..RENAMED_MAX_IDS`).
    next_renamed_id: u32,
    /// Lexical scopes of the code being translated, innermost last: each
    /// maps its bound names to renamed keys, or to None when its bindings
    /// keep their environment and merely shadow outer renames.
    lexical_frames: Vec<Vec<(Sym, Option<i32>)>>,
    /// The functions being translated, innermost last.
    lexical_functions: Vec<LexicalFunction>,
    // Root oxc compile scratch, restored/dropped after translating its subtree.
    // Capture positions are wrapper-local declaration byte offsets.
    pub oxc_eager_metadata: Option<fn(&mut WasmTranslator, &oxc_ast::ast::Program<'_>, lazy::LazySource<'_>) -> Option<oxc::Metadata>>,
    oxc_annex: std::collections::HashMap<u32, Sym>,
    /// Call-site positions (docs/error-stack.md): the byte offset at which
    /// the text of the function being translated starts (its source
    /// descriptor's start), and the anchor the next body translated takes.
    /// A call's marker holds its offset from the anchor.
    pub oxc_frame_anchor: Option<u32>,
    /// Parser byte positions of calls through linked module aliases or
    /// observed Object intrinsics in a promoted function. Every hint uses
    /// a runtime callee check and applies only to the current source.
    pub object_intrinsic_sites: Vec<(u32, &'static str)>,
    pub oxc_pending_anchor: Option<u32>,
    oxc_class_anchor: Option<u32>,
    /// Constructor field runs translated so far (`oxc_field_run`).
    field_runs: usize,
    oxc_plans: Vec<oxc::Plan>,
    // Native class-side initializer inherited only by lexical constructor arrows.
    oxc_constructor_initializer: Option<String>,
    oxc_classes: Vec<oxc::ClassSite>,
    oxc_templates: Vec<(u32, u32)>,
    oxc_captured: HashSet<u32>,
    /// Class self-references (`oxc::Metadata::class_self`) of the body
    /// being translated: their reads carry the `CLASS_SELF` marker.
    pub oxc_class_self: HashSet<u32>,
    /// The name `undefined` while translating a script in which every
    /// reference to it reads the global object's immutable property
    /// (`may_rebind_undefined`): such reads compile to the value itself
    /// instead of a lookup through every enclosing scope.
    undefined_reads: Option<Sym>,
    /// The names some declaration of the script being translated binds below
    /// its top level (global_names.rs); None for a script with `with` or direct
    /// eval, and for eval code. A reference to any other name resolves in the
    /// global environment, so it starts there (`fs_global_get`) instead of
    /// walking every enclosing environment.
    nested_names: Option<HashSet<Sym>>,
    /// While `nested_names` is set: whether some function of the script holds
    /// a direct eval, so each function checks its subtree before keeping the
    /// global proof (oxc `oxc_body_with_fields`).
    pub eval_subtrees: bool,
    /// Offscript's optional small-call ABI; the host compiler installs its dispatcher.
    pub optimize_scalar_arguments: bool,
    pub forwarded_functions: Vec<String>,
    /// Lexical strictness of the currently translated script/function.
    pub strict: bool,
    /// `this` in static field/block initializers is the class constructor,
    /// including when those expressions are translated in the top-level init.
    in_static_initialization: bool,
    /// Depth of `function_stack` where the current static initialization is
    /// inlined; `new.target` is undefined directly in that frame.
    static_initialization_frame: usize,
    /// For eval code: the global that receives the script's completion
    /// value. Only top-level statements (not function bodies) update it.
    pub completion: Option<String>,
    /// Lower the script as indirect eval code (EvalDeclarationInstantiation):
    /// sloppy var and function bindings become deletable global bindings,
    /// and lexical declarations live in a new environment.
    pub eval_code: bool,
    /// Lower `eval(...)` calls as direct eval through `$fs_direct_eval`.
    /// Only a separately compiled runtime provides it.
    pub direct_eval: bool,
    /// For direct eval code: the unit globals holding the caller's lexical
    /// and variable environments and `this`.
    pub eval_environment: Option<EvalEnvironment>,
    /// While lowering a parameter list: whether its function is not an
    /// arrow (and so has its own `arguments`). Direct eval there declares
    /// into the parameter environment.
    parameter_context: Option<bool>,
    /// Lowering a class field initializer (or an arrow within one), where
    /// eval code may not refer to `arguments`.
    in_field_initializer: bool,
    /// How many object environments may lie between the code being lowered
    /// and its function's own scope chain: the `with` statements around it,
    /// across function boundaries, plus one for direct eval code called
    /// inside `with` (object_environments.rs). Above zero, identifier
    /// references resolve through the binding objects.
    pub with_depth: usize,
    /// Functions whose `with` bodies are rewritten when they are finished.
    with_functions: HashSet<String>,
    /// Unique across REPL cells; normal modules use the default namespace.
    pub tagged_template_namespace: String,
    pub tagged_template_source: u64,
    /// Positive tiering only: (script index, bound namespace for a hot batch).
    pub tier0_template_context: Option<(u32, Option<u32>)>,
    // Each regular expression literal site caches its compiled record in a global.
    pub regexp_literal_sites: usize,
    /// `new` sites created so far; names their `NewSite` globals.
    pub new_sites: usize,
    /// The site global of each layout (keys in order, accessor bits) that
    /// `oxc_layout_prefix` made in the current module.
    layout_sites: HashMap<(Vec<i32>, u64), String>,
    /// Values live across a nested property expression in oxc_layout_prefix.
    layout_operands: usize,
    /// Constructor scratch nesting; separate slots for overlapping `new` expressions.
    new_scratch_depth: usize,
    /// Lowering the runtime's JavaScript preludes, whose `new` sites (nearly
    /// all errors) stay uncached and small.
    pub prelude: bool,
    tagged_template_sites: HashMap<(u64, u64), String>,
    /// Template sites created so far; names a module's site globals.
    pub tagged_template_site_count: usize,
    /// Lexical private names for the class bodies currently being lowered.
    /// The index in each frame is a class-local private field slot; at runtime
    /// the enclosing class scope captures a fresh environment for each eval.
    private_name_environments: Vec<Vec<(Sym, i32, i32, i32)>>,
    tier0_body_contexts: HashSet<std::sync::Arc<lazy::BodyContext>>,
    /// Resource-stack locals for the lexical scopes currently being lowered.
    resource_stack_locals: Vec<tarnik_ast::Name>,
    /// Whether each active resource stack must await disposal.
    resource_stack_async: Vec<bool>,
    /// Async-function context for the function scopes currently being lowered.
    async_function_scopes: Vec<bool>,
    /// Whether each function being lowered can suspend (async, generator or
    /// async generator); suspension lowering keeps loops' protected regions.
    suspendable_function_scopes: Vec<bool>,
    /// A named function-expression binding that is statically safe to use for
    /// a direct strict self-tail call in the current function.
    tail_self_targets: Vec<Option<TailSelfTarget>>,
    /// Returns inside a try/catch/finally region must use normal calls so the
    /// active exception and cleanup handlers remain on the Wasm stack.
    tail_call_barrier_depth: usize,
    enumerated_key: Option<String>,
    /// Unescaped `...rest` parameter lowered directly from `$arguments`
    /// without allocating a rest `$Array` when only `.length` / `[const_i]` are read.
    elided_rest: Option<(String, i32)>,
    /// Present only while translating the body of an explicit derived
    /// constructor. Nested ordinary functions get their own empty frame.
    pending_derived_constructor: bool,
    tier0_constructor_hooks: bool,
    derived_constructor_frames: Vec<bool>,
    /// Per translated function body (not leaf creations, which contain no
    /// direct eval): whether it is an arrow. new.target exists for a direct
    /// eval only inside some non-arrow function (or field initializer).
    pub(crate) arrow_frames: Vec<bool>,
    /// Derived constructors whose this binding lives in a shared cell
    /// because an arrow function inside them calls super().
    derived_super_cell_frames: Vec<bool>,
    pending_derived_super_cell: bool,
    /// Lexical arrows with a derived-this or new.target capture share a
    /// context cell. Ordinary functions deliberately start a new context.
    pending_derived_arrow_context: bool,
    derived_lexical_context_frames: Vec<bool>,
    /// The descriptors handed out to functions so far, placed by
    /// `resolve_function_sources` when the module's data is final.
    pub source_table: SourceTable,
    /// Ordinary oxc lazy candidates, indexed by byte start in the current script.
    pub oxc_lazy_candidates: HashMap<u32, lazy::OxcLazyCandidate>,
    pub lazy_script: u32,
    pub lazy_stubs: Vec<lazy::LazyStub>,
    pub tier0_creators: Vec<lazy::Tier0Creator>,
    /// Synthetic constructors created while lowering an opt-in tier-0 unit.
    /// Their identities/source descriptors stay separate when equal code shares.
    pub tier0_implicit_constructors: Vec<String>,
    /// Candidates kept eager by the translation context, by reason.
    pub lazy_blocked: std::collections::BTreeMap<&'static str, usize>,
}

/// A JavaScript name as part of a generated WAT identifier. WAT identifiers
/// hold only ASCII alphanumerics and `! # $ % & ' * + - . / : < = > ? @ \ ^ _
/// ` | ~`, but function names come from source: `'a b'() {}`, `'x;y'() {}`,
/// `é() {}`. Every other byte, and `%` itself, becomes `%XX` of its UTF-8
/// encoding. Two names can still map to the same text (`a%20b` and `a b`), which
/// is harmless: generated names are made unique by a counter keyed on this text.
/// The high bits of a call-site marker's constant (`oxc_site_marker`); the
/// low 24 bits are the site's offset from its frame's anchor.
pub const SITE_MARKER: i32 = 0x7A00_0000;
/// The offset of a marker that only ends the preceding calls' site.
pub const SITE_RESET: i32 = 0x00FF_FFFF;

/// Bits of `WasmTranslator::module_symbol_helpers`, and the helpers'
/// contracts. `(target, key) -> anyref`: the value of `target[key]`.
pub const SYMBOL_READ: u8 = 1;
/// `(target, key) -> anyref`: the own `$Property` if it is writable and holds
/// a Number, else the value of `target[key]`. Never JavaScript-visible: only
/// an update helper takes it.
pub const SYMBOL_CELL: u8 = 2;
/// `(value, mask) -> i32`: `value & mask`.
pub const SYMBOL_TEST: u8 = 4;
/// `(target, key, cell, mask) -> anyref`: store and return the new value.
pub const SYMBOL_AND: u8 = 8;
pub const SYMBOL_OR: u8 = 16;
pub const SYMBOL_XOR: u8 = 32;
/// `(target, key, value) -> ()`: store `value` into `target[key]`.
pub const SYMBOL_STORE: u8 = 64;

/// Whether call sites are marked (`OFFSCRIPT_CALL_SITES=0` turns it off,
/// for comparing generated code).
pub fn site_markers() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_CALL_SITES").as_deref() != Ok("0"))
}

fn wat_name_fragment(name: &str) -> String {
    let mut fragment = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric()
            || (byte != b'%' && b"!#$&'*+-./:<=>?@\\^_`|~".contains(&byte))
        {
            fragment.push(char::from(byte));
        } else {
            fragment.push_str(&format!("%{byte:02X}"));
        }
    }
    fragment
}

impl WasmTranslator {
    pub fn new(interner: Interner, module: WatModule) -> Self {
        let function = WatFunction::new("init".to_string());
        let data_offset = module.data_offset as i32 + 4;
        let source_table = SourceTable::new(module.function_keys().len());
        Self {
            module,
            function_stack: vec![function],
            suspending_function_stack: Vec::new(),
            interner,
            functions: Default::default(),
            init_code: Vec::new(),
            data_offset: data_offset + 4,
            identifiers_map: HashMap::new(),
            data_literal_text_keys: false,
            data_literal_text_offsets: HashMap::new(),
            current_block_number: 0,
            next_label: 0,
            continue_targets: Vec::new(),
            break_targets: Vec::new(),
            labelled_break_targets: Vec::new(),
            labelled_continue_targets: Vec::new(),
            pending_loop_labels: Vec::new(),
            async_functions: Vec::new(),
            generator_functions: Default::default(),
            async_generator_functions: Default::default(),
            has_async_iteration: false,
            module_wrapper: false,
            module_code: false,
            legacy_timers: true,
            prelude_call: None,
            prelude_call_error: None,
            may_use_regexp: true,
            may_use_normalizer: true,
            may_use_temporal: true,
            may_use_intl: true,
            web_features: u64::MAX,
            function_name_counters: Default::default(),
            translated_functions: Vec::new(),
            program_functions: None,
            global_record_preludes: Vec::new(),
            global_lexical_names: Default::default(),
            module_counters: Default::default(),
            module_constants: Default::default(),
            module_reads: Default::default(),
            module_numbers: Default::default(),
            module_symbols: Default::default(),
            module_symbol_helpers: 0,
            module_vars: Default::default(),
            global_const_names: Default::default(),
            function_hints: HashMap::new(),
            translated_function_hints: HashMap::new(),
            strict_hinted_functions: HashSet::new(),
            optimize_argument_forwarding: false,
            localize_lexicals: false,
            native_async_locals: false,
            localized_lexicals: Default::default(),
            next_renamed_id: 1,
            lexical_frames: Vec::new(),
            lexical_functions: Vec::new(),
            oxc_eager_metadata: None,
            oxc_annex: Default::default(),
            oxc_frame_anchor: None,
            object_intrinsic_sites: Vec::new(),
            oxc_pending_anchor: None,
            oxc_class_anchor: None,
            field_runs: 0,
            oxc_plans: Vec::new(),
            oxc_constructor_initializer: None,
            oxc_classes: Vec::new(),
            oxc_templates: Vec::new(),
            oxc_captured: HashSet::new(),
            oxc_class_self: HashSet::new(),
            optimize_scalar_arguments: false,
            forwarded_functions: Vec::new(),
            strict: false,
            in_static_initialization: false,
            static_initialization_frame: 0,
            tagged_template_namespace: "module".to_owned(),
            regexp_literal_sites: 0,
            new_sites: 0,
            layout_sites: HashMap::new(),
            layout_operands: 0,
            new_scratch_depth: 0,
            prelude: false,
            tagged_template_source: 0,
            tier0_template_context: None,
            tagged_template_sites: HashMap::new(),
            tagged_template_site_count: 0,
            completion: None,
            eval_code: false,
            direct_eval: false,
            eval_environment: None,
            parameter_context: None,
            in_field_initializer: false,
            with_depth: 0,
            undefined_reads: None,
            nested_names: None,
            eval_subtrees: false,
            with_functions: HashSet::new(),
            private_name_environments: Vec::new(),
            tier0_body_contexts: HashSet::new(),
            resource_stack_locals: Vec::new(),
            resource_stack_async: Vec::new(),
            async_function_scopes: Vec::new(),
            suspendable_function_scopes: Vec::new(),
            tail_self_targets: Vec::new(),
            tail_call_barrier_depth: 0,
            enumerated_key: None,
            elided_rest: None,
            pending_derived_constructor: false,
            tier0_constructor_hooks: false,
            derived_constructor_frames: Vec::new(),
            arrow_frames: Vec::new(),
            derived_super_cell_frames: Vec::new(),
            pending_derived_super_cell: false,
            pending_derived_arrow_context: false,
            derived_lexical_context_frames: Vec::new(),
            source_table,
            oxc_lazy_candidates: HashMap::new(),
            lazy_script: 0,
            lazy_stubs: Vec::new(),
            tier0_creators: Vec::new(),
            tier0_implicit_constructors: Vec::new(),
            lazy_blocked: Default::default(),
        }
    }

    /// Continue after a separately compiled runtime unit, for one script unit
    /// (docs/runtime-split.md). The runtime's functions are frozen: they stay
    /// visible by name but are neither rewritten nor emitted. The unit gets its
    /// own top-level `init` and interner; names, template sites and data
    /// placement continue from this translator so nothing collides.
    pub fn fork_unit(&self, interner: Interner) -> Self {
        let mut module = self.module.clone();
        module.freeze_functions();
        // Canonical runtime names stay in shared_data_offsets; only segments
        // owned by this unit belong in its writable data table.
        module.freeze_data();
        let mut unit = Self::new(interner, module);
        unit.legacy_timers = self.legacy_timers;
        unit.optimize_argument_forwarding = self.optimize_argument_forwarding;
        unit.localize_lexicals = self.localize_lexicals;
        unit.native_async_locals = self.native_async_locals;
        unit.optimize_scalar_arguments = self.optimize_scalar_arguments;
        unit.data_literal_text_keys = self.data_literal_text_keys;
        unit.function_name_counters = self.function_name_counters.clone();
        unit.functions = self.functions.clone();
        unit.tagged_template_namespace = self.tagged_template_namespace.clone();
        unit.tagged_template_source = self.tagged_template_source;
        unit.tagged_template_site_count = self.tagged_template_site_count;
        // The runtime's own sites keep their globals.
        unit.new_sites = self.new_sites;
        unit.has_async_iteration = false;
        unit
    }

    fn resolve_private_name(&self, name: Sym) -> Option<(i32, i32)> {
        let mut depth = 0;
        for environment in self.private_name_environments.iter().rev() {
            if let Some((_, slot, _, _)) = environment.iter().find(|(candidate, _, _, _)| *candidate == name) {
                return Some((depth, *slot));
            }
            if !environment.is_empty() {
                depth += 1;
            }
        }
        None
    }

    fn private_environment_instructions(&mut self, depth: i32) -> InstructionsList {
        vec![
            W::local_get("$scope"),
            W::i32_const(depth),
            W::call("$fs_private_environment_at"),
        ]
    }

    // this is exactly the same as the gen function name, but it just gets
    // the next function, doesn't advance the counters
    // TODO: refactor
    pub fn next_function_name(&mut self, s: Option<String>) -> String {
        let name = if let Some(s) = s {
            let s = s
                .strip_prefix("get ")
                .or_else(|| s.strip_prefix("set "))
                .or_else(|| s.strip_prefix("$"))
                .unwrap_or(&s);
            wat_name_fragment(s)
        } else {
            format!("function")
        };

        let entry = self.function_name_counters.entry(name.clone());
        match entry {
            Entry::Occupied(mut occupied) => {
                let next = occupied.get() + 1;
                format!("{name}-{next}")
            }
            Entry::Vacant(vacant) => {
                let next = 1;
                format!("{name}-{next}")
            }
        }
    }

    pub fn gen_function_name(&mut self, s: Option<String>) -> String {
        let name = if let Some(s) = s {
            let s = s
                .strip_prefix("get ")
                .or_else(|| s.strip_prefix("set "))
                .or_else(|| s.strip_prefix("$"))
                .unwrap_or(&s);
            wat_name_fragment(s)
        } else {
            format!("function")
        };

        let entry = self.function_name_counters.entry(name.clone());
        match entry {
            Entry::Occupied(mut occupied) => {
                let next = occupied.get() + 1;
                occupied.insert(next);
                format!("{name}-{next}")
            }
            Entry::Vacant(vacant) => {
                let next = 1;
                vacant.insert(next);
                format!("{name}-{next}")
            }
        }
    }

    fn add_symbol(&mut self, sym: Sym) -> i32 {
        if let Some(offset) = self.identifiers_map.get(&(sym.get() as i32)) {
            return *offset;
        }
        // Copy the interned UTF-16 bytes directly into the module's owned data;
        // no intermediate Vec<u16> or second lookup in identifiers_map.
        let bytes = bytemuck::cast_slice(self.interner.resolve_expect(sym).utf16()).to_vec();
        let (offset, _) = self.module.add_data(bytes);
        self.identifiers_map.insert(sym.get() as i32, offset as i32);
        offset as i32
    }

    /// Resolve an interned name through lexical renames without an AST wrapper.
    pub fn add_identifier_symbol(&mut self, sym: Sym) -> i32 {
        let barrier = self.lexical_functions.last().map_or(0, |function| function.depth);
        let renamed = self.lexical_frames[barrier..]
            .iter()
            .rev()
            .find_map(|frame| frame.iter().find(|(name, _)| *name == sym).map(|(_, renamed)| *renamed));
        match renamed.flatten() {
            Some(key) => key,
            None => self.add_symbol(sym),
        }
    }

    fn pop_lexical_renames(&mut self) {
        self.lexical_frames.pop();
    }

    /// Function translation boundary: renames never cross it.
    fn enter_lexical_function(&mut self, allow_renames: bool) {
        self.lexical_functions.push(LexicalFunction {
            depth: self.lexical_frames.len(),
            allow_renames,
        });
    }

    fn exit_lexical_function(&mut self) {
        let depth = self.lexical_functions.pop().map_or(0, |function| function.depth);
        self.lexical_frames.truncate(depth);
    }

    fn current_function(&mut self) -> &mut WatFunction {
        self.function_stack.last_mut().unwrap()
    }

    /// The value of `new.target` where the lowered code runs: undefined
    /// directly in a static initializer (a function-like context of its own,
    /// possibly inlined into `init`, which has no such local).
    fn new_target_value(&mut self) -> W {
        let in_static_initializer = self.in_static_initialization
            && self.static_initialization_frame == self.function_stack.len();
        // Class field initializers (and arrows in them) see undefined too.
        if in_static_initializer
            || self.in_field_initializer
            || !self.current_function().locals.contains_key(tarnik_ast::NameText::new("$new_target"))
        {
            W::ref_null_any()
        } else {
            W::local_get("$new_target")
        }
    }

    /// Async generator bodies run as synchronous generator coroutines, so
    /// their awaits are suspensions which the async generator driver settles.
    fn in_async_generator(&self) -> bool {
        self.function_stack
            .last()
            .is_some_and(|function| self.async_generator_functions.iter().any(|n| n == &function.name))
    }

    /// The marker for an await in the current function body.
    fn await_marker(&self, used: bool) -> W {
        match (self.in_async_generator(), used) {
            (true, true) => W::call("$__yield_await__"),
            (true, false) => W::call("$__yield_await_drop__"),
            (false, true) => W::call("$__await__"),
            (false, false) => W::call("$__await_drop__"),
        }
    }

    fn uses_derived_lexical_this_cell(&self) -> bool {
        self.derived_lexical_context_frames
            .last()
            .copied()
            .unwrap_or(false)
            && !self
                .derived_constructor_frames
                .last()
                .copied()
                .unwrap_or(false)
    }

    fn derived_this_access_guard(&self) -> InstructionsList {
        if self
            .derived_constructor_frames
            .last()
            .copied()
            .unwrap_or(false)
        {
            let mut guard = if self.derived_super_cell_frames.last().copied().unwrap_or(false) {
                derived_cell_refresh()
            } else {
                Vec::new()
            };
            guard.extend([
                W::local_get("$__fs_derived_this_initialized"),
                W::call("$fs_require_derived_this"),
            ]);
            guard
        } else {
            Vec::new()
        }
    }

    fn derived_this_value(&self) -> InstructionsList {
        if self
            .derived_lexical_context_frames
            .last()
            .copied()
            .unwrap_or(false)
            && !self
                .derived_constructor_frames
                .last()
                .copied()
                .unwrap_or(false)
        {
            vec![
                W::local_get("$this"),
                W::call("$fs_derived_this_from_cell"),
            ]
        } else {
            vec![W::local_get("$this")]
        }
    }

    fn derived_this_access_value(&self) -> InstructionsList {
        if self.uses_derived_lexical_this_cell() {
            self.derived_this_value()
        } else {
            [self.derived_this_access_guard(), vec![W::local_get("$this")]].concat()
        }
    }

    fn lexical_arrow_captured_this(&mut self) -> W {
        let has_this_param = self
            .current_function()
            .params
            .iter()
            .any(|(maybe_name, _)| maybe_name.as_ref().is_some_and(|n| n == "$this"));
        let is_static_init = self.current_function().name == "init" && self.in_static_initialization;
        if has_this_param || is_static_init {
            W::local_get("$this")
        } else {
            self.init_this()
        }
    }

    /// `this` in top-level code: the global object, or a direct eval's caller's.
    fn init_this(&self) -> W {
        match &self.eval_environment {
            Some(environment) => W::global_get(&environment.this),
            None => W::global_get("$global_this"),
        }
    }

    /// The variable environment that a direct eval at this point declares into.
    fn direct_eval_var_scope(&mut self) -> Vec<W> {
        if self.parameter_context.is_some() {
            return vec![W::local_get("$scope")];
        }
        if self.current_function().locals.contains_key(tarnik_ast::NameText::new("$annex_b_var_scope")) {
            return vec![W::local_get("$annex_b_var_scope")];
        }
        if self.current_function().name == "init"
            || self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")) {
            if let Some(environment) = &self.eval_environment {
                return vec![W::global_get(&environment.var_scope), W::ref_cast(WasmType::r#ref("$Scope"))];
            }
            return vec![W::global_get("$global_scope"), W::ref_cast(WasmType::r#ref("$Scope"))];
        }
        // A function containing direct eval saves its variable environment.
        vec![W::local_get("$scope")]
    }

    fn finish_direct_eval(&mut self, callee: &tarnik_ast::Name, arguments: &tarnik_ast::Name, receiver: Option<W>) -> InstructionsList {
        let mut instructions = Vec::new();
        let this = if self.current_function().name == "init" {
            vec![if self.in_static_initialization { W::local_get("$this") } else { self.init_this() }]
        } else if self.derived_constructor_frames.last().copied().unwrap_or(false) {
            let mut code = self.derived_this_access_guard();
            code.push(W::local_get("$this"));
            code
        } else if self.derived_lexical_context_frames.last().copied().unwrap_or(false) {
            vec![W::local_get("$this"), W::call("$fs_derived_this_from_cell")]
        } else {
            vec![W::local_get("$this")]
        };
        let var_scope = self.direct_eval_var_scope();
        let in_function = (self.current_function().name != "init"
            && !self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")))
            || self.eval_environment.as_ref().is_some_and(|environment| !environment.global);
        let in_parameters = self.parameter_context == Some(true);
        // Arrows take `super()` from the nearest function that is not one.
        // Only arrows up to script or eval code have no constructor at all.
        let derived_constructor = self.arrow_frames.iter().rev().zip(self.derived_constructor_frames.iter().rev())
            .find(|(arrow, _)| !**arrow).is_some_and(|(_, derived)| *derived);
        // new.target is available where the function has its own; at top
        // level of direct eval code, the eval's caller's is passed on.
        // An arrow's $new_target local captures its owner's; arrows only up
        // to script code have none (ordinary eval code inherits its caller's).
        let owner_has_new_target = self.arrow_frames.iter().any(|arrow| !arrow)
            || self.eval_environment.as_ref().is_some_and(|environment| !environment.global);
        let new_target = (self.current_function().locals.contains_key(tarnik_ast::NameText::new("$new_target")) && owner_has_new_target
            || self.in_field_initializer
            || self.in_static_initialization)
            .then(|| vec![self.new_target_value()]);
        let in_class = self.private_name_environments.iter().any(|names| !names.is_empty());
        let flags = i32::from(self.strict)
            | (i32::from(in_function) << 1)
            | (i32::from(in_parameters) << 2)
            | (i32::from(derived_constructor) << 3)
            | (i32::from(self.in_field_initializer || self.in_static_initialization) << 4)
            | (i32::from(new_target.is_some()) << 5)
            | (i32::from(in_class) << 7)
            | (i32::from(self.with_depth > 0) << 8)
            | (i32::from(self.parameter_context.is_some()) << 9);
        instructions.push(W::local_get(callee));
        instructions.extend(receiver.clone());
        instructions.extend([
            W::local_get(arguments),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::local_get("$scope"),
        ]);
        instructions.extend(var_scope);
        instructions.extend(this);
        instructions.extend(new_target.unwrap_or_else(|| vec![W::ref_null_any()]));
        // Immutable metadata in the unit's static data, shared by every call.
        let mut private_names = String::new();
        for names in &self.private_name_environments {
            push_private_frame(&mut private_names, names.iter().map(|(name, ..)| self.interner.resolve_expect(*name)));
        }
        let (private_at, private_length) = self.insert_data_string(&private_names);
        instructions.extend([
            self.module.data_address(private_at), W::i32_const(private_length),
            W::i32_const(flags),
            W::call(if receiver.is_some() { "$fs_direct_eval_with_base" } else { "$fs_direct_eval" }),
        ]);
        instructions
    }

    fn enter_function(&mut self, function: WatFunction) {
        self.function_stack.push(function);
    }

    pub fn exit_function(&mut self) {
        let function = self.function_stack.pop().unwrap();
        let name = function.name.clone();
        self.module.add_function(function);
        if self.with_depth > 0 {
            object_environments::rewrite(&mut self.module, &name, true);
        } else if self.with_functions.remove(name.as_str()) {
            object_environments::rewrite(&mut self.module, &name, false);
        }
    }

    fn enter_block(&mut self) {
        self.current_block_number += 1;
    }

    fn exit_block(&mut self) {
        self.current_block_number -= 1;
    }

    fn current_block_name(&self) -> String {
        format!("$block-{}", self.current_block_number)
    }

    // Splitting a suspended function also uses these labels in function names.
    // Allocation order is stable across compilations at different placements.
    fn fresh_block_name(&mut self) -> String {
        let id = self.next_label;
        self.next_label += 1;
        format!("$block-label-{id}")
    }

    fn current_loop_name(&self) -> String {
        format!("$loop-{}", self.current_block_number)
    }

    fn current_loop_break_name(&self) -> String {
        format!("$break-{}", self.current_block_number)
    }

    fn current_continue_block_name(&self) -> String {
        format!("$continue-{}", self.current_block_number)
    }

    fn active_continue_target(&self) -> String {
        self.continue_targets
            .last()
            .cloned()
            .unwrap_or_else(|| self.current_continue_block_name())
    }

    fn active_break_target(&self) -> String {
        self.break_targets
            .last()
            .cloned()
            .unwrap_or_else(|| self.current_loop_break_name())
    }

    fn begin_iteration_body(
        &mut self,
        break_target: &str,
        continue_target: &str,
    ) -> (usize, Vec<Sym>) {
        self.break_targets.push(break_target.to_owned());
        self.continue_targets.push(continue_target.to_owned());
        let label_start = self.labelled_continue_targets.len();
        let pending_labels = std::mem::take(&mut self.pending_loop_labels);
        self.labelled_continue_targets.extend(
            pending_labels
                .iter()
                .copied()
                .map(|label| (label, continue_target.to_owned())),
        );
        (label_start, pending_labels)
    }

    fn end_iteration_body(&mut self, (label_start, pending_labels): (usize, Vec<Sym>)) {
        self.labelled_continue_targets.truncate(label_start);
        self.pending_loop_labels = pending_labels;
        self.continue_targets.pop();
        self.break_targets.pop();
    }

    // Emit once per module, only when lowering a native array-pattern hole.
    // Keep this out of the shared runtime so programs without elisions pay no
    // code-size cost; linked units can call the existing iterator primitives.
    fn ensure_pattern_elision_step(&mut self) {
        if self.module.get_function("$fs_iterator_elision_step").is_some() {
            return;
        }
        let mut function = WatFunction::new("fs_iterator_elision_step");
        function.add_param("$iterator", &WasmType::Anyref);
        function.add_param("$next", &WasmType::Anyref);
        function.set_results(vec![WasmType::Anyref]);
        // Intrinsic next methods still compute their values. Only the user
        // result's value getter is skipped; next/result/done validation stays.
        function.add_instructions(vec![
            W::local_get("$iterator"), W::local_get("$next"),
            W::call("$get_iterator_next"), W::call("$is_iterator_done"),
            W::r#if(vec![W::global_get("$fs_iterator_done_marker"), W::Return], None),
            W::ref_null_any(),
        ]);
        self.module.add_function(function);
    }

    // IteratorStepValue marks an iterator exhausted when next, done, or value
    // throws. Set the flag before invoking guest code and clear it only once
    // an element has been obtained; cleanup must not close a failed step.
    fn pattern_iterator_step(
        iterator: &str,
        next: &str,
        done: &str,
        step: &str,
        value: &str,
        read_value: bool,
    ) -> InstructionsList {
        let mut available = Vec::new();
        if read_value {
            available.extend([W::local_get(step), W::local_set(value)]);
        }
        available.extend([W::i32_const(0), W::local_set(done)]);
        // fs_iterator_step returns the value itself, or a done marker.
        vec![
            W::ref_null_any(), W::local_set(value),
            W::local_get(done), W::I32Eqz,
            W::r#if(vec![
                W::i32_const(1), W::local_set(done),
                W::local_get(iterator), W::local_get(next),
                W::call(if read_value { "$fs_iterator_step" } else { "$fs_iterator_elision_step" }), W::local_set(step),
                W::local_get(step), W::call("$fs_iterator_step_done"), W::I32Eqz,
                W::r#if(available, None),
                W::ref_null_any(), W::local_set(step),
            ], None),
        ]
    }

    // Keep conditional var-pattern values outside declaration arguments so
    // hoisting sees their canonical four-argument form, even without binding
    // optimization. This applies to computed keys as well as defaults.
    fn append_pattern_binding(&mut self, result: &mut InstructionsList, key: i32, mut value: InstructionsList, kind: Option<&VarType>) {
        let saved = if kind.is_some_and(|kind| matches!(kind, VarType::Var)) && value.iter().any(W::is_block_type) {
            let saved = self.current_function().add_local("$pattern_var_initializer", WasmType::Anyref);
            result.append(&mut value);
            result.push(W::local_set(&saved));
            value.push(W::local_get(&saved));
            Some(saved)
        } else { None };
        result.extend([W::local_get("$scope"), self.module.data_address(key)]);
        result.extend(value);
        if let Some(kind) = kind { result.extend([W::I32Const(kind.to_i32()), W::call("$declare_variable")]); }
        else { result.push(W::call("$assign_variable")); }
        if let Some(saved) = saved { result.extend([W::ref_null_any(), W::local_set(saved)]); }
    }

    /// A class constructor is construct-only. The check runs before
    /// parameter initialization, right after the function's own scope is
    /// created: creating the scope is unobservable, and keeping the ordinary
    /// entry sequence first lets the binding pass move bindings to locals.
    fn insert_class_constructor_check(&mut self, function_name: &str) {
        let entry = [
            W::local_get("$parentScope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
        ];
        let function = self.module.get_function_mut(function_name).unwrap();
        let mut body = function.body.borrow_mut();
        let at = if body.starts_with(&entry) { entry.len() } else { 0 };
        body.splice(
            at..at,
            [
                W::local_get("$meta"),
                W::call("$is_new_target"),
                W::I32Eqz,
                W::r#if(vec![W::call("$fs_class_constructor_call_error")], None),
            ],
        );
    }

    fn translate_arrow_super_call_with(
        &mut self,
        lower_arguments: impl FnOnce(&mut Self, &str, &str) -> InstructionsList,
    ) -> InstructionsList {
        assert!(
            self.uses_derived_lexical_this_cell(),
            "unsupported super() outside a derived constructor or its arrow functions"
        );
        let cell = self.current_function().add_local(
            "$derived_super_cell",
            WasmType::Ref("$JSArgs".into(), Nullable::True),
        );
        let super_constructor = self
            .current_function()
            .add_local("$derived_super_constructor", WasmType::Anyref);
        let arguments = self.current_function().add_local(
            "$derived_super_arguments",
            WasmType::Ref("$JSArgs".into(), Nullable::True),
        );
        let argument_temp = self
            .current_function()
            .add_local("$derived_super_argument", WasmType::Anyref);
        let receiver = self
            .current_function()
            .add_local("$derived_super_receiver", WasmType::Anyref);
        let slot = |index: i32| {
            vec![
                W::local_get(&cell),
                W::i32_const(index),
                W::array_get("$JSArgs"),
            ]
        };
        let mut instructions = vec![
            W::local_get("$this"),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::local_set(&cell),
            ..slot(3),
            W::call("$get_own_prototype"),
            W::local_set(&super_constructor),
        ];
        instructions.extend(lower_arguments(self, &arguments, &argument_temp));
        instructions.extend(vec![
            W::local_get(&super_constructor),
            W::call("$fs_require_constructor"),
            W::local_set(&super_constructor),
            ..slot(4),
            ..slot(1),
            W::local_get(&super_constructor),
            W::call("$fs_prepare_derived_super_receiver"),
            W::local_set(&receiver),
            ..slot(5),
            W::local_get(&super_constructor),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::local_get(&receiver),
            W::local_get(&arguments),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::call("$fs_call_super"),
            W::local_set(&argument_temp),
            W::ref_null(WasmType::ref_null("$JSArgs")),
            W::local_set(&arguments),
            W::ref_null_any(),
            W::local_set(&super_constructor),
            // BindThisValue is checked only after argument evaluation and the
            // superclass call, so those effects/errors keep specification order.
            ..slot(2),
            W::RefTest(WasmType::NullRef),
            W::r#if(vec![], Some(vec![W::call("$fs_derived_super_twice_error")])),
            W::local_get(&argument_temp),
            W::local_get(&receiver),
            W::call("$fs_super_constructor_result"),
            W::local_set(&receiver),
            W::ref_null_any(),
            W::local_set(&argument_temp),
            W::local_get(&cell),
            W::i32_const(0),
            W::local_get(&receiver),
            W::array_set("$JSArgs"),
            W::local_get(&cell),
            W::i32_const(2),
            W::global_get("$global_this"),
            W::array_set("$JSArgs"),
            ..if self.tier0_constructor_hooks { vec![W::local_get(&receiver), ..slot(5), W::call("$fs_tier0_initialize_fields")] } else { Vec::new() },
            W::local_get(&receiver),
            W::ref_null_any(),
            W::local_set(&receiver),
            W::ref_null(WasmType::ref_null("$JSArgs")),
            W::local_set(&cell),
        ]);
        instructions
    }

    fn can_split_expression_sequence(&self) -> bool {
        self.derived_constructor_frames.last() != Some(&true)
            && !self.suspendable_function_scopes.last().copied().unwrap_or(false)
            && self.resource_stack_locals.is_empty()
    }

    // Shared by both frontends; only effect-free immediate operands disappear.
    fn immediate_comparison(lhs: &[W], rhs: &[W], strict: bool, negate: bool) -> Option<InstructionsList> {
        let (operand, constant) = match (Self::immediate_operand(lhs), Self::immediate_operand(rhs)) {
            (_, Some(constant)) => (lhs, constant),
            (Some(constant), _) => (rhs, constant),
            _ => return None,
        };
        let mut test = match constant {
            None if strict => {
                let mut code = operand.to_vec();
                code.push(W::ref_test(WasmType::NullRef));
                code
            }
            Some(immediate) if strict => {
                let mut code = operand.to_vec();
                code.extend([W::i32_const(immediate), W::call("$fs_is_immediate")]);
                code
            }
            None | Some(2) => {
                let mut code = operand.to_vec();
                code.push(W::call("$fs_loose_nullish"));
                code
            }
            _ => return None,
        };
        if negate { test.push(W::I32Eqz); }
        test.push(W::ref_i31());
        Some(test)
    }

    pub(crate) fn emit_template_object_at(&mut self, identifier: u64, offset: Option<u32>, count: usize, mut element: impl FnMut(&mut Self, usize) -> (InstructionsList, InstructionsList)) -> (String, InstructionsList) {
        let key = (self.tagged_template_source, identifier);
        let site = if let Some(existing) = self.tagged_template_sites.get(&key) {
            existing.clone()
        } else {
            let name = format!("$fs_template_site_{}_{}", self.tagged_template_namespace, self.tagged_template_site_count);
            self.tagged_template_site_count += 1;
            self.module.globals.insert(name.clone().into(), Global {
                name: name.clone().into(), ty: WasmType::Anyref,
                init: vec![W::ref_null_any()], mutable: true,
            });
            self.tagged_template_sites.insert(key, name.clone());
            name
        };

        let raw_local = self.current_function().add_local("$template_raw", WasmType::ref_null("$Array"));
        let cooked_local = self.current_function().add_local("$template_cooked", WasmType::ref_null("$Array"));
        let count = count as i32; // checked by syntax_support
        let mut initialize = vec![
            W::i32_const(count), W::call("$create_array"), W::local_set(&raw_local),
            W::i32_const(count), W::call("$create_array"), W::local_set(&cooked_local),
        ];
        for index in 0..count as usize {
            let (raw, cooked) = element(self, index);
            initialize.extend([W::local_get(&raw_local), W::ref_cast(WasmType::r#ref("$Array")), W::i32_const(index as i32)]);
            initialize.extend(raw);
            initialize.push(W::call("$fs_template_set"));
            initialize.extend([W::local_get(&cooked_local), W::ref_cast(WasmType::r#ref("$Array")), W::i32_const(index as i32)]);
            initialize.extend(cooked);
            initialize.push(W::call("$fs_template_set"));
        }
        initialize.extend([
            W::local_get(&cooked_local), W::ref_cast(WasmType::r#ref("$Array")),
            W::local_get(&raw_local), W::ref_cast(WasmType::r#ref("$Array")),
            W::call("$fs_template_finish"), W::global_set(site.as_str()),
            W::ref_null(WasmType::ref_null("$Array")), W::local_set(&raw_local),
            W::ref_null(WasmType::ref_null("$Array")), W::local_set(&cooked_local),
        ]);
        let value_local = self.current_function().add_local("$template_value", WasmType::Anyref);
        let (key_code, get, put) = if let Some(((script, base), offset)) = self.tier0_template_context
            .filter(|(_, base)| base.is_some() || !self.lazy_stubs.is_empty()).zip(offset) {
            let namespace = if let Some(base) = base { W::i32_const(base as i32) } else {
                self.module.globals.entry("$fs_tier0_template_namespace".into()).or_insert_with(|| Global {
                    name: "$fs_tier0_template_namespace".into(), ty: WasmType::I32, mutable: false, init: vec![W::i32_const(0)],
                });
                W::global_get("$fs_tier0_template_namespace")
            };
            (vec![namespace, W::I64Const(((u64::from(script) << 32) | u64::from(offset)) as i64)],
             "$fs_tier0_template_get", "$fs_tier0_template_put")
        } else {
            // A unit's placed marker receives a nonreused native Parse Node ID.
            // The immutable compiler metadata global is never read by guest
            // code and drops out at reachability; no object is retained here.
            let name = format!("{site}_key");
            let marker = if let Some(global) = self.module.globals.get(name.as_str()) {
                let W::I32Const(marker) = global.init[0] else { unreachable!() }; marker
            } else {
                let marker = self.module.data_offset as i32;
                self.module.add_raw_data(vec![0; 4]);
                self.module.globals.insert(name.clone().into(), Global {
                    name: name.into(), ty: WasmType::I32, mutable: false, init: vec![W::I32Const(marker)],
                });
                marker
            };
            (vec![self.module.data_address(marker)], "$fs_template_native_get", "$fs_template_native_put")
        };
        let mut realm_initialize: Vec<_> = initialize.iter().map(W::deep_clone).collect();
        for instruction in &mut realm_initialize {
            if *instruction == W::global_set(site.as_str()) { *instruction = W::local_set(&value_local); }
        }
        realm_initialize.extend(key_code.iter().map(W::deep_clone));
        realm_initialize.extend([W::local_get(&value_local), W::call(put)]);
        let mut lookup = key_code;
        lookup.extend([W::call(get), W::local_set(&value_local), W::local_get(&value_local),
            W::RefTest(WasmType::NullRef), W::r#if(realm_initialize, None)]);
        let clear_name = format!("{}_clear", site.trim_start_matches('$'));
        if self.module.get_function(&clear_name).is_none() {
            let mut clear = WatFunction::new(clear_name.as_str());
            clear.set_body(vec![W::ref_null_any(), W::global_set(site.as_str())]);
            self.module.add_function(clear);
        }
        lookup.extend([W::call("$fs_template_native_cache"), W::r#if(vec![
            W::global_get("$fs_realm_count"), W::I32Eqz, W::r#if(vec![
                // Register first: allocation/interruption must never leave
                // a published array without its clearing setter.
                W::ref_func(format!("${clear_name}")), W::call("$fs_template_register_cache"),
                W::local_get(&value_local), W::global_set(site.as_str()),
            ], None),
        ], None)]);
        // Share the miss/initialization body between native and recipe paths.
        // Recipes select null here and omit native cache publication below.
        let realm = vec![W::call("$fs_template_native_cache"), W::r#if(
            vec![W::global_get(site.as_str()), W::local_set(&value_local)],
            Some(vec![W::ref_null_any(), W::local_set(&value_local)])),
            W::local_get(&value_local), W::RefTest(WasmType::NullRef), W::r#if(lookup, None)];
        // A factory's native children can be recreated by its hot batch. Their
        // local globals are distinct but must refer to the original site object.
        // An initial shared site always follows an emitted stub, so its namespace
        // is reserved (empty lazy programs cannot accidentally share base zero).
        if let Some((script, base)) = self.tier0_template_context.filter(|(_, base)| base.is_some() || !self.lazy_stubs.is_empty()) {
            if let Some(offset) = offset {
                let key = (u64::from(script) << 32) | u64::from(offset);
                let namespace = if let Some(base) = base { W::i32_const(base as i32) } else {
                    self.module.globals.entry("$fs_tier0_template_namespace".into()).or_insert_with(|| Global {
                        name: "$fs_tier0_template_namespace".into(), ty: WasmType::I32, mutable: false, init: vec![W::i32_const(0)],
                    });
                    W::global_get("$fs_tier0_template_namespace")
                };
                initialize.extend([namespace.clone(), W::I64Const(key as i64), W::global_get(site.as_str()), W::call("$fs_tier0_template_put")]);
                initialize = vec![namespace, W::I64Const(key as i64), W::call("$fs_tier0_template_get"), W::global_set(site.as_str()),
                    W::global_get(site.as_str()), W::RefTest(WasmType::NullRef), W::r#if(initialize, None)];
            }
        }
        let single = vec![W::global_get(site.as_str()), W::call("$is_null_or_undefined"), W::r#if(initialize, None),
            W::global_get(site.as_str()), W::local_set(&value_local)];
        // The compiler selects this branch before optimization. Single-realm
        // programs retain their original cached-global read. Realm-capable
        // caches are cleared before the first realm creation, then never hold
        // an array again. Their authoritative values live in each realm map.
        (value_local.to_string(), vec![W::call("$fs_template_realm_cache"), W::r#if(realm, Some(single))])

    }

    fn emit_yield_star(&mut self, value: InstructionsList, will_use_return: bool) -> InstructionsList {
        if self.in_async_generator() {
            return self.emit_async_yield_star(value, will_use_return);
        }

        let iterator = self.current_function().add_local("$yield_star_iterator", WasmType::Anyref);
        let next_method = self.current_function().add_local("$yield_star_next", WasmType::Anyref);
        let step = self.current_function().add_local("$yield_star_step", WasmType::Anyref);
        let resume_value = self.current_function().add_local("$yield_star_resume", WasmType::Anyref);
        let mode = self.current_function().add_local("$yield_star_mode", WasmType::I32);
        let loop_label = format!("$yield_star_loop{iterator}");
        let break_label = format!("$yield_star_break{iterator}");

        let normal_step = vec![
            W::local_get(&iterator), W::local_get(&next_method), W::local_get(&resume_value),
            W::call("$fs_iterator_call_with_value"), W::local_set(&step),
        ];
        let throwing_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_throw_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![
                    W::local_get(&iterator), W::i32_const(0), W::call("$fs_iterator_close"),
                    W::call("$fs_yield_star_missing_throw"),
                ],
                Some(vec![
                    W::local_get(&iterator), W::local_get(&step), W::local_get(&resume_value),
                    W::call("$fs_iterator_call_with_value"), W::local_set(&step),
                ]),
            ),
        ];
        let returning_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_return_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![W::local_get(&resume_value), W::throw("$GeneratorReturn")],
                Some(vec![
                    W::local_get(&iterator), W::local_get(&step), W::local_get(&resume_value),
                    W::call("$fs_iterator_call_with_value"), W::local_set(&step),
                ]),
            ),
        ];

        let yield_call = "$__yield_delegate__";
        let yield_catches = vec![
            (
                "$JSException".to_string(),
                vec![
                    W::local_set(&resume_value), W::i32_const(1), W::local_set(&mode),
                ],
            ),
            (
                "$GeneratorReturn".to_string(),
                vec![
                    W::local_set(&resume_value), W::i32_const(2), W::local_set(&mode),
                ],
            ),
        ];
        let yield_site = W::r#try(
            vec![
                W::local_get(&step), W::ref_null_any(), W::local_set(&step),
                W::call(yield_call), W::local_set(&resume_value),
            ],
            yield_catches.into_iter().map(|(name, body)| (name.into(), body)).collect(),
            None,
        );

        let iteration = vec![
            W::local_get(&mode), W::i32_eqz(),
            W::r#if(normal_step, Some(vec![
                W::local_get(&mode), W::i32_const(1), W::I32Eq,
                W::r#if(throwing_step, Some(returning_step)),
            ])),
            W::local_get(&step), W::call("$is_iterator_done"),
            W::r#if(
                vec![
                    W::local_get(&mode), W::i32_const(2), W::I32Eq,
                    W::r#if(
                        vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::throw("$GeneratorReturn"),
                        ],
                        Some(vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::local_set(&step), W::br(&break_label),
                        ]),
                    ),
                ],
                Some(vec![
                    W::i32_const(0), W::local_set(&mode),
                    // GeneratorYield returns the delegate's exact iterator
                    // result object without reading its `value` property.
                    yield_site,
                    W::br(&loop_label),
                ]),
            ),
        ];

        let mut instructions = value;
        instructions.extend([
            W::call("$get_iterator"), W::local_set(&iterator),
            W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next_method),
            W::ref_null_any(), W::local_set(&resume_value),
            W::i32_const(0), W::local_set(&mode),
            W::block(&break_label, Signature::default(), vec![W::r#loop(&loop_label, iteration)]),
        ]);
        instructions.extend([W::ref_null_any(), W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&next_method), W::ref_null_any(), W::local_set(&resume_value)]);
        if will_use_return { instructions.push(W::local_get(&step)); }
        instructions.extend([W::ref_null_any(), W::local_set(&step)]);
        instructions
    }

    /// Async `yield*` (15.5.5 with generatorKind async). Every delegate result
    /// is awaited before it is checked; its value is yielded without a further
    /// await, and resumption completions are forwarded to next/throw/return.
    fn emit_async_yield_star(
        &mut self,
        value: InstructionsList,
        will_use_return: bool,
    ) -> InstructionsList {
        let iterator = self.current_function().add_local("$yield_star_iterator", WasmType::Anyref);
        let next_method = self.current_function().add_local("$yield_star_next", WasmType::Anyref);
        let step = self.current_function().add_local("$yield_star_step", WasmType::Anyref);
        let resume_value = self.current_function().add_local("$yield_star_resume", WasmType::Anyref);
        let mode = self.current_function().add_local("$yield_star_mode", WasmType::I32);
        let loop_label = format!("$yield_star_loop{iterator}");
        let break_label = format!("$yield_star_break{iterator}");
        let awaited = self.await_marker(true);

        let call = |method: Vec<W>| {
            vec![
                W::local_get(&iterator), ..method, W::local_get(&resume_value), W::call("$create_arguments_1"),
                W::call("$fs_async_iterator_call"), W::local_set(&step),
            ]
        };
        let normal_step = call(vec![W::local_get(&next_method)]);
        let throwing_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_throw_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![
                    // Give the delegate a chance to clean up, then report the
                    // protocol violation (AsyncIteratorClose, normal completion).
                    W::local_get(&iterator), W::call("$fs_async_iterator_return"), W::local_tee(&step),
                    W::call("$fs_async_iterator_has_result"),
                    W::r#if(
                        vec![
                            W::local_get(&step), awaited.clone(),
                            W::call("$fs_async_iterator_result"), W::Drop,
                        ],
                        None,
                    ),
                    W::call("$fs_yield_star_missing_throw"),
                ],
                Some(call(vec![W::local_get(&step)])),
            ),
        ];
        let returning_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_return_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![W::local_get(&resume_value), awaited.clone(), W::throw("$GeneratorReturn")],
                Some(call(vec![W::local_get(&step)])),
            ),
        ];
        // IteratorValue errors propagate from yield*; only the suspension
        // itself is inside the resumption handler.
        let yield_site = W::r#try(
            vec![
                W::local_get(&resume_value), W::ref_null_any(), W::local_set(&resume_value),
                W::call("$__yield__"), W::local_set(&resume_value),
            ],
            vec![
                (
                    "$JSException".into(),
                    vec![W::local_set(&resume_value), W::i32_const(1), W::local_set(&mode)],
                ),
                (
                    "$GeneratorReturn".into(),
                    vec![W::local_set(&resume_value), W::i32_const(2), W::local_set(&mode)],
                ),
            ],
            None,
        );
        let iteration = vec![
            W::local_get(&mode), W::i32_eqz(),
            W::r#if(normal_step, Some(vec![
                W::local_get(&mode), W::i32_const(1), W::I32Eq,
                W::r#if(throwing_step, Some(returning_step)),
            ])),
            W::ref_null_any(), W::local_set(&resume_value),
            W::local_get(&step), W::ref_null_any(), W::local_set(&step), awaited,
            W::call("$fs_async_iterator_result"), W::local_tee(&step),
            W::call("$is_iterator_done"),
            W::r#if(
                vec![
                    W::local_get(&mode), W::i32_const(2), W::I32Eq,
                    W::r#if(
                        vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::throw("$GeneratorReturn"),
                        ],
                        Some(vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::local_set(&step), W::br(&break_label),
                        ]),
                    ),
                ],
                Some(vec![
                    W::i32_const(0), W::local_set(&mode),
                    W::local_get(&step), W::call("$get_iterator_result_value"), W::local_set(&resume_value),
                    W::ref_null_any(), W::local_set(&step),
                    yield_site,
                    W::br(&loop_label),
                ]),
            ),
        ];

        let mut instructions = value;
        instructions.extend([
            W::call("$fs_get_async_iterator"), W::local_set(&iterator),
            W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next_method),
            W::ref_null_any(), W::local_set(&resume_value),
            W::i32_const(0), W::local_set(&mode),
            W::block(&break_label, Signature::default(), vec![W::r#loop(&loop_label, iteration)]),
            W::ref_null_any(), W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&next_method),
        ]);
        instructions.extend([W::ref_null_any(), W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&next_method), W::ref_null_any(), W::local_set(&resume_value)]);
        if will_use_return { instructions.push(W::local_get(&step)); }
        instructions.extend([W::ref_null_any(), W::local_set(&step)]);
        instructions
    }

    // Shared encoding and text-key reuse for both syntax frontends.
    fn write_data_literal_key(&mut self, key: Sym, out: &mut Vec<u8>, keys: &mut Vec<usize>) {
        let units = self.interner.resolve_expect(key).utf16();
        let length = units.len() as u32;
        let offset = if self.data_literal_text_keys {
            // Text-only keys are raw too: a later REPL cell must
            // not turn a previous cell's map-local key canonical.
            let bytes = bytemuck::cast_slice(units);
            if let Some(offset) = self.module.data_offset_of(bytes) {
                i32::try_from(offset).expect("data offset")
            } else if let Some(offset) = self.data_literal_text_offsets.get(&key) {
                *offset
            } else {
                let offset = i32::try_from(self.module.add_raw_data(bytes.to_vec())).expect("data offset") | 1;
                self.data_literal_text_offsets.insert(key, offset);
                offset
            }
        } else {
            let offset = self.add_symbol(key);
            keys.push(out.len());
            offset
        };
        out.extend(offset.to_le_bytes());
        out.extend(length.to_le_bytes());
    }

    /// Shared native constructor cache. Run after argument evaluation, which
    /// may mutate the constructor's prototype. Derived/Proxy allocation and
    /// mutable-prototype invalidation keep the runtime's general fallback.
    fn cached_new_setup(
        &mut self,
        value: &str,
        constructor: &str,
        new_instance: &str,
        metadata: &str,
        defer_receiver: &str,
        site_local: &str,
    ) -> InstructionsList {
        // An ordinary construction takes the prototype and the metadata from
        // the site's cache (`fs_new_instance`); a derived or Proxy
        // constructor creates its receiver itself.
        let site = format!("$fs_new_site_{}_{}", self.tagged_template_namespace, self.new_sites);
        self.new_sites += 1;
        self.module.globals.insert(site.clone().into(), Global {
            name: site.clone().into(),
            ty: WasmType::ref_null("$NewSite"),
            init: vec![W::ref_null(WasmType::ref_null("$NewSite"))],
            mutable: true,
        });
        // The hit for a constructor whose prototype never changes (a class's)
        // is inline: compare the constructor, allocate, set the prototype.
        vec![
            W::global_get(&site),
            W::local_get(value),
            W::call("$fs_new_site_defer_receiver"),
            W::local_set(defer_receiver),
            W::local_get(value),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::local_set(constructor),
            W::local_get(defer_receiver),
            W::I32Eqz,
            W::r#if(
                vec![
                    W::global_get(&site),
                    W::ref_test(WasmType::r#ref("$NewSite")),
                    W::I32Eqz,
                    W::r#if(vec![W::call("$fs_new_site"), W::global_set(&site)], None),
                    W::global_get(&site),
                    W::local_tee(site_local),
                    W::struct_get("$NewSite", "$fast"),
                    W::local_get(constructor),
                    W::RefEq,
                    W::r#if(
                        vec![
                            W::call("$create_object"),
                            W::local_tee(new_instance),
                            W::local_get(site_local),
                            W::struct_get("$NewSite", "$prototype"),
                            W::struct_set("$Object", "$own_prototype"),
                        ],
                        Some(vec![
                            W::local_get(site_local),
                            W::local_get(constructor),
                            W::call("$fs_new_instance"),
                            W::local_set(new_instance),
                        ]),
                    ),
                    W::local_get(site_local),
                    W::struct_get("$NewSite", "$metadata"),
                    W::local_set(metadata),
                ],
                Some(vec![
                    W::ref_null(WasmType::ref_null("$Object")),
                    W::local_set(new_instance),
                    W::local_get(constructor),
                    W::ref_cast(WasmType::r#ref("$Function")),
                    W::call("$fs_create_constructor_metadata"),
                    W::local_set(metadata),
                ]),
            ),
        ]
    }

    /// An operand that is exactly undefined (`None`) or an i31 immediate
    /// (null 2, true 1, false 0) as lowering emits them.
    fn immediate_operand(code: &[W]) -> Option<Option<i32>> {
        match code {
            [W::RefNull(WasmType::Anyref)] => Some(None),
            [W::I32Const(value @ 0..=2), W::RefI31] => Some(Some(*value)),
            _ => None,
        }
    }

    /// Runtime helper for a binary bitwise operator, numbered as `fs_bitwise`
    /// numbers them. Each takes two evaluated operands.
    fn bitwise_helper(operation: i32) -> &'static str {
        match operation {
            0 => "$fs_bit_and",
            1 => "$fs_bit_or",
            2 => "$fs_bit_xor",
            3 => "$fs_bit_shl",
            4 => "$fs_bit_shr",
            5 => "$fs_bit_ushr",
            _ => unreachable!("bitwise operation {operation}"),
        }
    }

    fn additional_functions(&self) -> String {
        "".into()
    }

    pub fn insert_data_string(&mut self, s: &str) -> (i32, i32) {
        if s.is_empty() {
            (-1, 0)
        } else {
            let utf16_string: WString<LittleEndian> = WString::from(s);
            let bytes = utf16_string.into_bytes();
            let value = bytemuck::cast_slice(&bytes);
            self.insert_data(value)
        }
    }
    pub fn insert_data(&mut self, s: &[u16]) -> (i32, i32) {
        let length = s.len();
        let (offset, _) = self.module.add_data_bytes(bytemuck::cast_slice(s));
        (offset as i32, length as i32)
    }

    /// Whether statements being lowered contribute to an eval completion.
    fn completion_target(&self) -> Option<String> {
        self.completion
            .clone()
            .filter(|_| self.function_stack.len() == 1 && !self.in_static_initialization)
    }
}


pub fn generate_data_string<'a, I>(pairs: I) -> Vec<u8>
where
    I: IntoIterator<Item = &'a (usize, Vec<u8>)>,
    I::IntoIter: Clone,
{
    let pairs = pairs.into_iter();
    let count = pairs.clone().count();
    let mut result: Vec<u8> = Vec::with_capacity(4 + count * 8);

    // First 4 bytes - length of entries (little-endian)
    result.extend_from_slice(&(count as i32).to_le_bytes());

    // For each pair, add offset (4 bytes) and length (4 bytes)
    for (offset, str) in pairs {
        let offset = *offset as i32;
        result.extend_from_slice(&offset.to_le_bytes());

        // length needs to be divided by 2 cause we're dealing with UTF-16 strings
        if str.len() % 2 == 1 {
            panic!("A data string has length not dividable by 2, it's not an UTF-16 string");
        }
        let len = (str.len() as i32) / 2;
        result.extend_from_slice(&len.to_le_bytes());
    }

    result
}

/// A compiler-owned symbolic name, independent of either syntax tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Identifier(Sym);
impl Identifier {
    pub(crate) fn new(sym: Sym) -> Self { Self(sym) }
    pub(crate) fn sym(self) -> Sym { self.0 }
}
#[doc(hidden)]
pub trait IdentifierName { fn sym(&self) -> Sym; }
impl IdentifierName for Identifier { fn sym(&self) -> Sym { self.0 } }

impl WasmTranslator {

    pub fn add_identifier(&mut self, identifier: &impl IdentifierName) -> i32 {
        self.add_identifier_symbol(identifier.sym())
    }

    /// A lexical scope whose bindings keep their environment: its names
    /// resolve to their original keys until `pop_lexical_renames`.
    pub(crate) fn push_lexical_shadows(&mut self, names: impl IntoIterator<Item = impl IdentifierName>) {
        self.lexical_frames
            .push(names.into_iter().map(|name| (name.sym(), None)).collect());
    }

    /// Push one lexical scope frame where each entry is either renamed to a
    /// fresh synthetic key (`localize == true`) or shadowed to its original
    /// data key (`localize == false`), returning the binding keys in order.
    ///
    /// Synthetic keys are `RENAMED_TAG | seq`, independent of the original
    /// name's data offset (which may live in a relocatable unit's data range).
    /// No data is added, and `localized_lexicals` maps each synthetic key back
    /// to its original name offset for `lexical_locals::promote`.
    pub(crate) fn push_lexical_frame(&mut self, names: &[(Identifier, bool)]) -> Vec<i32> {
        let mut frame = Vec::with_capacity(names.len());
        let mut keys = Vec::with_capacity(names.len());
        for &(name, localize) in names {
            let original = self.add_symbol(name.sym());
            if localize {
                let key = RENAMED_TAG | (self.next_renamed_id as i32);
                self.next_renamed_id += 1;
                self.localized_lexicals.insert(key, original);
                frame.push((name.sym(), Some(key)));
                keys.push(key);
            } else {
                frame.push((name.sym(), None));
                keys.push(original);
            }
        }
        self.lexical_frames.push(frame);
        keys
    }

    pub(crate) fn translate_named_function_expression(
        &mut self,
        name: Option<impl IdentifierName>,
        creation: InstructionsList,
    ) -> InstructionsList {
        let Some(name) = name else {
            return creation;
        };
        let binding = self.add_identifier(&name);
        let name_text = self.interner.resolve_expect(name.sym()).to_string();
        let (name_data, name_length) = self.insert_data_string(&name_text);
        let outer_scope = self
            .current_function()
            .add_local("$outer-function-name-scope", WasmType::r#ref("$Scope"));
        let function_value = self
            .current_function()
            .add_local("$named-function-value", WasmType::Anyref);
        // Const plus the function bit (VARIABLE_CONST | VARIABLE_FUNC): the
        // self-name binding is immutable, and sloppy-mode writes to it are
        // ignored by the runtime. The value stays within the compact i31
        // binding metadata, so no metadata allocation is added.
        const FUNCTION_NAME_VARIABLE_FLAGS: i32 = 0b0001_0001;
        let body = vec![
            W::local_get("$scope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
            W::local_get("$scope"),
            self.module.data_address(binding),
            W::i32_const(FUNCTION_NAME_VARIABLE_FLAGS),
            W::call("$fs_predeclare_lexical"),
            ..creation,
            self.module.data_address(name_data),
            W::i32_const(name_length),
            W::call("$new_static_string"),
            W::call("$fs_set_function_name"),
            W::local_set(&function_value),
            W::local_get("$scope"),
            self.module.data_address(binding),
            W::local_get(&function_value),
            W::i32_const(FUNCTION_NAME_VARIABLE_FLAGS),
            W::call("$declare_variable"),
        ];
        let mut result = vec![W::local_get("$scope"), W::local_set(&outer_scope)];
        result.extend(finally::lower(
            self.current_function(),
            body,
            vec![W::local_get(&outer_scope), W::local_set("$scope")],
        ));
        result.push(W::local_get(&function_value));
        result
    }

    /// Whether a reference to `identifier` here resolves in the global
    /// environment (see `nested_names`). `arguments` is bound implicitly.
    pub(crate) fn resolves_globally(&self, identifier: &impl IdentifierName) -> bool {
        self.with_depth == 0
            && identifier.sym() != Sym::ARGUMENTS
            && self.nested_names.as_ref().is_some_and(|names| !names.contains(&identifier.sym()))
    }

    pub(crate) fn translate_identifier(&mut self, identifier: &impl IdentifierName) -> InstructionsList {
        if self.with_depth == 0 && self.undefined_reads == Some(identifier.sym()) {
            return vec![W::ref_null_any()];
        }
        if self.resolves_globally(identifier) {
            let offset = self.add_identifier(identifier);
            return vec![self.module.data_address(offset), W::call("$fs_global_get")];
        }
        let offset = self.add_identifier(identifier);
        vec![
            W::local_get("$scope"),
            self.module.data_address(offset),
            W::call("$get_variable".to_string()),
        ]
    }

    /// The callee of a call inside `with` that is an identifier: GetValue of
    /// its reference, and the reference's this value, the binding object
    /// when it resolved to an object environment (object_environments.rs).
    pub(crate) fn with_identifier_callee(&mut self, identifier: &impl IdentifierName) -> (InstructionsList, W) {
        let offset = self.add_identifier(identifier);
        let reference = self.current_function().add_local("$call_reference", WasmType::ref_null("$Scope"));
        let receiver = self.current_function().add_local("$call_receiver", WasmType::Anyref);
        let callee = vec![
            W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_with_resolve_binding"),
            W::local_tee(&reference), W::call("$fs_with_reference_this"), W::local_set(&receiver),
            W::local_get(&reference), self.module.data_address(offset), W::call("$fs_with_get_binding_reference"),
            W::ref_null(WasmType::ref_null("$Scope")), W::local_set(&reference),
        ];
        (callee, W::local_get(&receiver))
    }

    // A declared function's closure is created without a name; its name is the
    // binding identifier (ECMAScript InstantiateFunctionObject).
    pub(crate) fn with_declared_function_name(&mut self, mut creation: InstructionsList, name: &impl IdentifierName) -> InstructionsList {
        let text = self.interner.resolve_expect(name.sym()).to_string();
        let (offset, length) = self.insert_data_string(&text);
        creation.extend([
            self.module.data_address(offset),
            W::i32_const(length),
            W::call("$new_static_string"),
            W::call("$fs_set_function_name"),
        ]);
        creation
    }

    pub(crate) fn emit_arguments_forwarder(
        &mut self,
        mut code: InstructionsList,
        this_arg: InstructionsList,
        returns: bool,
    ) -> InstructionsList {
        let receiver = self
            .current_function()
            .add_local("$forward_receiver", WasmType::Anyref);
        let method = self
            .current_function()
            .add_local("$forward_method", WasmType::Anyref);
        let offset = self.insert_data_string("apply").0;
        code.extend([
            W::local_tee(&receiver),
            self.module.data_address(offset),
            W::call("$fs_read_named_property"),
            W::local_set(&method),
            W::local_get(&method),
            W::local_get(&receiver),
        ]);
        code.extend(this_arg);
        code.extend([W::local_get("$arguments"), W::call("$fs_forward_apply")]);
        code.push(if returns { W::Return } else { W::Drop });
        code
    }

}

impl<T: IdentifierName + ?Sized> IdentifierName for &T { fn sym(&self) -> Sym { (**self).sym() } }
