//! Opt-in bytecode execution. Oxc prepares supported script roots and function
//! bodies as data; unrepresented contexts retain the native compiler fallback.
mod allocation_stats;
pub(crate) mod scope_stats;
pub(crate) mod block_slots;
#[cfg(test)]
mod streaming_tests;
mod body_names;
mod emission_scopes;
use emission_scopes::EmissionScopes;
mod name_indices;
use anyhow::{Context, Result, ensure};
use oxc_ast::ast::*;
use std::collections::HashMap;
use foldhash::{HashMap as FastMap, HashMapExt, HashSet as FastSet, HashSetExt};
use tarnik_ast::{WatModule, WatFunction, WatInstruction as W, WasmType as T};

mod stream_scope;
mod stream_catalog;
mod stream_emit;
pub(crate) mod direct;
mod direct_eval;
mod census;
mod creators;
mod class_methods;
mod class_recipes;
mod recipes;
mod islands;
mod runtime;
pub(crate) mod speculation;
mod leaf_reads;
pub(crate) mod read_feedback;
pub(crate) mod profiling;
pub(crate) mod linked;
mod suspension;
mod resources;
mod object_env;
pub(crate) mod expressions;
pub(crate) mod deferred;
mod preparse;

/// None leaves tiering disabled. Zero selects the ordinary eager compiler.
pub fn threshold() -> Result<Option<u32>> {
    std::env::var("OFFSCRIPT_TIER_THRESHOLD")
        .ok()
        .map(|value| {
            if value == "inf" {
                Ok(u32::MAX)
            } else {
                value
                    .parse()
                    .context("OFFSCRIPT_TIER_THRESHOLD must be an unsigned integer or inf")
            }
        })
        .transpose()
}

// Compact instructions: opcode followed by little-endian operands, no padding.
// Registers are u16; addresses are u32. Only compiler-produced bytecode is loaded.
#[macro_use]
mod opcodes;
pub use opcodes::opcode_counts;
pub(crate) use opcodes::census_enabled;

// Append a new handler and its name without a number: it gets a secondary
// byte. Assign a vacant primary byte only for measured hot dispatches or a
// fixed-width rewrite family. Keep existing primary numbers and update the
// dispatch ABI guards for stored bodies, linked units and tier-up batches
// on wire changes. See the stored-code table in docs/tier0-fast-paths.md.
opcodes! {
escape 121;
enum Op {
    Return = 0,
    Undefined = 1,
    Null = 2,
    True = 3,
    False = 4,
    Number = 5,
    Load = 6,
    Store = 7,
    This = 8,
    Read = 9,
    Write = 10,
    Get = 11,
    Call = 12,
    Add = 13,
    Sub = 14,
    Mul = 15,
    Div = 16,
    Rem = 17,
    Equal = 18,
    Throw = 19,
    Resolve = 20,
    Jump = 21,
    JumpFalse = 22,
    JumpTrue = 23,
    NotEqual = 24,
    LooseEqual = 25,
    LooseNotEqual = 26,
    Less = 27,
    LessEqual = 28,
    Greater = 29,
    GreaterEqual = 30,
    BitAnd = 31,
    BitOr = 32,
    BitXor = 33,
    Shl = 34,
    Shr = 35,
    Ushr = 36,
    Neg = 37,
    Plus = 38,
    Not = 39,
    BitNot = 40,
    Typeof = 41,
    TypeofName = 42,
    Increment = 43,
    Decrement = 44,
    Numeric = 45,
    String = 46,
    Object = 47,
    Array = 48,
    DefineNamed = 49,
    DefineKey = 50,
    Prototype,
    Element = 52,
    GetKey = 53,
    PutNamed,
    PutKey = 55,
    ReferenceKey = 56,
    PropertyKey = 57,
    ReadReference = 58,
    In = 59,
    Instanceof = 60,
    WriteLocal,
    TailCall = 62,
    Construct = 63,
    Closure = 64,
    ApplyStringLiteral = 65,
    FunctionKey = 66,
    EnterScope = 67,
    LeaveScope = 68,
    InitLexical = 69,
    WriteVar = 70,
    CloneScope = 71,
    Pattern = 72,
    JumpNullish = 73,
    JumpNotNullish = 74,
    ToString = 75,
    Handler = 76,
    EndHandler = 77,
    Iterator = 78,
    IteratorNext = 79,
    IteratorStep = 80,
    IteratorDone = 81,
    IteratorClose = 82,
    IteratorCloseThrow = 83,
    Append = 84,
    AppendHole,
    Spread = 86,
    ObjectSpread = 87,
    CallSpread = 88,
    ConstructSpread = 89,
    Clear = 90,
    JumpDefined = 91,
    RequireObject = 92,
    Exclusions = 93,
    Exclude = 94,
    ObjectRest = 95,
    PatternStep = 96,
    Argument = 97,
    RestArguments = 98,
    PatternSkip = 99,
    GeneratorStart = 100,
    Suspend = 101,
    Resume = 102,
    ResumeKind = 103,
    IteratorThrow,
    IteratorReturn,
    IteratorCall = 106,
    IteratorValue = 107,
    MissingThrow,
    AsyncIterator = 109,
    AsyncIteratorCall,
    AsyncIteratorResult = 111,
    AsyncIteratorReturn,
    AsyncIteratorHasResult,
    IteratorResultDone = 114,
    AsyncIteratorStep = 115,
    Exp = 116,
    DeleteKey = 117,
    DeleteName,
    NewTarget = 119,
    ForInIterator = 120,
    ForInNext,
    ParameterBodyScope = 122,
    DeleteNamed = 123,
    SuperBase = 124,
    SuperGetNamed = 125,
    SuperGetKey,
    SuperPutNamed,
    SuperPutKey,
    DerivedThis = 129,
    DerivedSuperBase = 130,
    DerivedReturn = 131,
    SuperConstructor = 132,
    SuperCall = 133,
    SuperCallSpread = 134,
    DerivedClosure = 135,
    DerivedPattern = 136,
    LexicalNewTarget = 137,
    LexicalSuperConstructor = 138,
    LexicalSuperCall = 139,
    LexicalSuperCallSpread = 140,
    PrivateGet = 141,
    PrivatePut = 142,
    PrivateIn = 143,
    RecipeClosure = 144,
    RecipePattern = 145,
    DerivedRecipeClosure = 146,
    DerivedRecipePattern = 147,
    DirectEval,
    LegacyTimer,
    LegacyTimerSpread,
    Intrinsic = 151,
    Integer = 152,
    CurrentScope = 153,
    EmptyArguments = 154,
    ClassSource = 155,
    Template = 156,
    RegExp = 157,
    InitializerName = 158,
    SiteClosure = 159,
    ResourceNew,
    ResourceAdd,
    ResourceDispose,
    NamedSiteClosure = 163,
    BigInt = 164,
    DirectEvalSpread,
    WithEnter,
    WithRead = 167,
    WithResolve = 168,
    WithTypeofName,
    WithDelete,
    WithWrite,
    WithReadReference = 172,
    WithWriteVar,
    WithReferenceThis = 174,
    AnnexB,
    ArgumentVector,
    ArgumentSet = 177,
    DeleteSuper,
    Int32 = 179,
    Uint32 = 180,
    ReadCached = 181,
    WriteCached = 182,
    InitCached = 183,
    ReadSlot = 184,
    WriteSlot = 185,
    ReadVarSlot = 186,
    WriteVarSlot = 187,
    FieldRunCheck = 188,
    FieldRunTry = 189,
    FieldRunRecord = 190,
    FeedbackCall = 191,
    FeedbackTailCall = 192,
    FeedbackConstruct = 193,
    FeedbackCallSpread = 194,
    FeedbackConstructSpread = 195,
    FeedbackSuperCall = 196,
    FeedbackSuperCallSpread = 197,
    FeedbackLexicalSuperCall = 198,
    FeedbackLexicalSuperCallSpread = 199,
    EnterFrame = 200,
    LeaveFrame = 201,
    ReadFrame = 202,
    WriteFrame = 203,
    WriteConstFrame = 204,
    IncrementLocal = 205,
    DecrementLocal = 206,
    TryCreate = 207,
    TryDefine = 208,
    TryDefineFixed = 209,
    TryDefineConfigurable = 210,
    TryDefineNamedFixed = 211,
    TryDefineNamedConfigurable = 212,
    ObjectMethod = 213,
    DescriptorLiteral = 214,
    GetRegisterKey = 215,
    BuildLiteral = 216,
    LeafParameterDescriptor = 217,
    LeafBinding = 218,
    // Binding-based leaf projections share their marker and use the next
    // instruction to distinguish the four certified bodies.
    ProbeLocal = 219,
    ReadGlobalData = 220,
    LoadForLess = 221,
    TryCreateProperties = 222,
    TryDefineProperties = 223,
    DefinePropertiesMethod,
    ObjectCallee = 225,
    PutNamedSite = 226,
    WriteSaved = 227,
    SkipResolution = 228,
    IncrementFrame = 229,
    DecrementFrame = 230,
    LoadForGet = 231,
    LoadForGetKey = 232,
    SkipToReadSlot = 233,
    DescriptorRecipe = 234,
    ActualProperty = 235,
    ForwardActualApply = 236,
    ForwardActualSlice,
    ActualObject = 238,
    ActualLength = 239,
    ActualIndex = 240,
    ForwardSliceChain,
    ApplyLiteral = 242,
    EmptyStringAdd = 243,
    TypeofLiteral = 244,
    ForInNextOrDone = 245,
    EnumeratedGet = 246,
    EnumeratedPut = 247,
    TestNamedFunction = 248,
    TryOwnQuery = 249,
    OwnView = 250,
    QueryIn = 251,
    PrimeCallee = 252,
    ProbeCallee = 253,
    RepeatArgument = 254,
    ResolveSaved = 255,
    // Only emitted for a sandbox eval root, never in a stored unit.
    EvalVarScope,
}
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LexicalBinding { key: u32, flags: u32, release: bool, symbol: u32 }
#[derive(serde::Serialize, serde::Deserialize)]
struct LexicalLayout { bindings: Vec<LexicalBinding>, captured: bool, stats: u8, frame: Option<u16> }
impl LexicalLayout {
    fn count(&self) -> u32 { self.bindings.len() as u32 | ((self.stats as u32) << 28) }
    fn encoded_len(&self) -> usize { if self.frame.is_some() { 0 } else { 4 + self.bindings.len() * 8 } }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Creation { at: usize, start: u32, end: u32, environments: Vec<usize> }

#[derive(serde::Serialize, serde::Deserialize)]
struct TemplateSite { at: usize, start: u32, quasis: Vec<(Vec<u16>, Option<Vec<u16>>)> }

#[derive(serde::Serialize, serde::Deserialize)]
struct RegExpSite { at: usize, pattern: Vec<u16>, flags: Vec<u16> }

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Body {
    deferred: Option<usize>,
    /// A creation plan's body whose children are all created in its own
    /// Scope, outside any lexical environment (deferred/plan.rs).
    flat_plan: bool,
    deferred_creators: bool,
    source_end: u32,
    regexps: Vec<RegExpSite>,
    templates: Vec<TemplateSite>,
    /// Calls and constructions: their pc (offset in the record) and the byte
    /// offset of the call in the function's text.
    call_sites: Vec<(u32, u32)>,
    /// Original script byte anchor of the call-site offsets (class or function).
    call_anchor: Option<u32>,
    class_sources: Vec<(usize, u32, u32, Option<u32>)>,
    no_tierup: bool,
    code: Vec<u8>,
    context_ops: Vec<u32>,
    private_fixups: Vec<(usize, String)>,
    creations: Vec<Creation>,
    layouts: Vec<LexicalLayout>,
    layout_fixups: Vec<u32>,
    islands: Vec<(usize, u8, u32, Vec<usize>, (u32, u32))>,
    names: body_names::Names,
    fixups: Vec<u32>,
    scope_keys: Vec<u32>,
    binding_flags: Vec<u32>,
    release: Vec<bool>,
    register_inputs: RegisterInputs,
    release_arguments: bool,
    own_scope: bool,
    dynamic_bindings: bool,
    arguments: bool,
    arrow: bool,
    non_simple: bool,
    suspension: u8, // 0 ordinary, 1 generator, 2 async, 3 async generator
    constructor: u8,
    derived_super_cell: bool,
    strings: Vec<Vec<u16>>,
    string_fixups: Vec<u32>,
    jumps: Vec<u32>,
    registers: u16,
    parameters: u32,
    /// Static sites of function-level bindings, finished when `scope_keys`
    /// are final: (opcode offset, name index, write).
    slot_sites: Vec<(u32, u32, bool)>,
    /// Cached sites of names the body does not declare: (opcode offset,
    /// name index, Scopes the body adds above its closure's at the site,
    /// write). First-call placement makes them static from the function's
    /// free-name table.
    pub(crate) capture_sites: Vec<(u32, u32, u16, bool)>,
}

// A placed, scope-free body with only register-input operations may receive
// its parameter slots directly from another live interpreter window.
const REGISTER_INPUTS: u32 = 1 << 13;

const UNOBSERVED_RECEIVER: u32 = 1 << 16;

// One serialized byte, like the previous bool. A previously serialized true
// is a register window whose receiver still needs ordinary conversion.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct RegisterInputs(u8);

impl RegisterInputs {
    fn flags(self, scope_flags: u32) -> u32 {
        if scope_flags & !4 != 0 { return 0; }
        match self.0 {
            1 => REGISTER_INPUTS,
            2 => REGISTER_INPUTS | UNOBSERVED_RECEIVER,
            _ => 0,
        }
    }
}

const SIMPLE_RETURN: u32 = 1 << 14;
const DEFAULT_NUMBER_RETURN: u32 = 1 << 15;
/// Flag of a direct eval whose value a strict function returns. Only the
/// interpreter reads it; the eval itself gets the flags below it.
const EVAL_TAIL: u16 = 1 << 10;
pub(crate) const PARAM_FEEDBACK_OPEN: u32 = 1 << 17;
pub(crate) const HAS_PARAM_FEEDBACK: u32 = 1 << 18;
pub(crate) const PARAM_FEEDBACK_SECOND: u32 = 1 << 19;
pub(crate) const HAS_SCRIPT_CALL_FEEDBACK: u32 = 1 << 20;
// Only an interpreter-owned module entry publishes its generator scope.
const MODULE_ROOT: u32 = 1 << 21;

/// Certify the first instructions of a fully placed body. Deferred and eager
/// placement use the same proof. Keep the original bytecode for ordinary entry.
fn return_flag(code: &[u8], flags: u32, parameters: u32) -> u32 {
    if flags & !(REGISTER_INPUTS | UNOBSERVED_RECEIVER | 4) != 0 { return 0; }
    let Some(body) = code.get(36..) else { return 0 };
    // Load a parameter, use a Number literal only for undefined, then
    // return that same parameter. Jumps still have record-relative offsets
    // here, in both eager and deferred placement.
    if let [load, lo, hi, defined, target @ ..] = body
        && *load == Op::Load.primary() && *defined == Op::JumpDefined.primary()
        && u32::from(u16::from_le_bytes([*lo, *hi])) < parameters
        && target.starts_with(&56u32.to_le_bytes()) && body.get(8) == Some(&(Op::Number.primary()))
        && body.get(17..24) == Some(&[Op::Store.primary(), *lo, *hi, *load, *lo, *hi, Op::Return.primary()])
    {
        return SIMPLE_RETURN | DEFAULT_NUMBER_RETURN;
    }
    let length = match body {
        [op, lo, hi, ..] if *op == Op::Load.primary()
            && u32::from(u16::from_le_bytes([*lo, *hi])) < parameters => 3,
        [op, ..] if *op == Op::Number.primary() => 9,
        [op, ..] if [Op::Undefined, Op::Null, Op::True, Op::False, Op::This].iter().any(|v| v.primary() == *op) => 1,
        _ => return 0,
    };
    if body.get(length) == Some(&(Op::Return.primary())) { SIMPLE_RETURN } else { 0 }
}

impl Body {
    // Symbolic operands hold their table index until placement. Keep only the
    // relative offset in side tables; all returned bytecode fits Wasm32's
    // signed address range (checked at the end of emission).
    fn operand(code: &[u8], offset: u32) -> (usize, usize) {
        let at = offset as usize;
        (at, u32::from_le_bytes(code[at..at + 4].try_into().unwrap()) as usize)
    }

    /// Emission is complete: keep only payload and the known placement tail.
    /// Trim meaningful slack before accumulating the next function's buffers.
    fn compact(&mut self) {
        fn trim<T>(data: &mut Vec<T>) {
            if (data.capacity() - data.len()) * std::mem::size_of::<T>() >= 64 {
                data.shrink_to_fit();
            }
        }
        let final_code = self.placed_code_len();
        if self.code.capacity().saturating_sub(final_code) >= 64 {
            self.code.shrink_to(final_code);
        }
        trim(&mut self.context_ops);
        trim(&mut self.private_fixups);
        trim(&mut self.creations);
        for creation in &mut self.creations { trim(&mut creation.environments); }
        trim(&mut self.layouts);
        for layout in &mut self.layouts { trim(&mut layout.bindings); }
        trim(&mut self.layout_fixups);
        trim(&mut self.islands);
        for island in &mut self.islands { trim(&mut island.3); }
        trim(&mut self.names.words);
        trim(&mut self.names.heap);
        trim(&mut self.fixups);
        trim(&mut self.scope_keys);
        trim(&mut self.binding_flags);
        trim(&mut self.release);
        trim(&mut self.strings);
        for text in &mut self.strings { trim(text); }
        trim(&mut self.string_fixups);
        trim(&mut self.jumps);
        trim(&mut self.capture_sites);
        trim(&mut self.regexps);
        trim(&mut self.templates);
        trim(&mut self.class_sources);
    }
    fn heap_layouts(&self) -> bool { self.layouts.iter().any(|layout| layout.frame.is_none()) }
    fn placed_code_len(&self) -> usize {
        self.code.len() + self.scope_keys.len() * 8
            + crate::param_feedback::max_trailer_len(self.parameters, self.no_tierup, self.suspension)
            + call_sites_len(&self.call_sites)
            + self.layouts.iter().map(LexicalLayout::encoded_len).sum::<usize>()
    }
    fn preparation_cost(&self) -> usize { self.deferred.unwrap_or(self.code.len()) }
    pub(crate) fn constructor(&self) -> u8 { self.constructor }
    pub(crate) fn needs_creations(&self) -> bool { !self.creations.is_empty() || !self.islands.is_empty() }
    pub(crate) fn island_requests(&self) -> Vec<(u8, u32)> {
        self.islands.iter().map(|&(_, kind, ordinal, _, _)| (kind, ordinal)).collect()
    }
}

/// What a cached variable site names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Site {
    /// A binding this function declares.
    Own,
    /// A name no Scope of this function declares: a capture or a global.
    Capture,
    /// A binding of a Scope this function opens without declaring it here
    /// (a class's inner name).
    Inner,
}

enum Reference<'a> {
    /// A target whose evaluation always throws before the RHS runs.
    InvalidCall,
    Local(u16),
    Frame(block_slots::FrameBinding),
    /// A binding declared below the script's top level, found where the
    /// site's cache says (`cached_names`).
    Cached(&'a str, Site),
    Binding(&'a str, u16),
    Named(&'a str, u16),
    Key(u16, u16, bool),
    Private(&'a str, u16),
    SuperNamed(&'a str, u16),
    SuperKey(u16, u16),
}
fn binary_op(operator: &str) -> Option<Op> {
    Some(match operator {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Rem,
        "**" => Op::Exp,
        "===" => Op::Equal,
        "!==" => Op::NotEqual,
        "==" => Op::LooseEqual,
        "!=" => Op::LooseNotEqual,
        "<" => Op::Less,
        "<=" => Op::LessEqual,
        ">" => Op::Greater,
        ">=" => Op::GreaterEqual,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        ">>>" => Op::Ushr,
        "in" => Op::In,
        "instanceof" => Op::Instanceof,
        _ => return None,
    })
}
#[derive(Clone, Copy)]
enum Target<'a> {
    Binding(&'a BindingPattern<'a>, u8),
    Assignment(&'a AssignmentTarget<'a>),
    MaybeDefault(&'a AssignmentTargetMaybeDefault<'a>),
    Identifier(&'a IdentifierReference<'a>, Option<&'a Expression<'a>>),
}
enum PatternKey<'a> { Name(&'a str), Expression(&'a PropertyKey<'a>) }
/// `default` has the name it gives an anonymous function.
struct Prepared<'a> { target: Target<'a>, default: Option<(&'a Expression<'a>, Option<&'a str>)>, reference: Option<Reference<'a>> }

#[derive(Clone)]
enum CleanupKind<'a> { Handler, Finally(&'a BlockStatement<'a>), Iterator(u16), AsyncIterator(u16), PatternIterator(u16, u16), Resources(u16, bool) }
#[derive(Clone)]
struct Cleanup<'a> { slot: u16, depth: usize, branches: usize, catches: usize, kind: CleanupKind<'a> }

struct Branch<'a> {
    breaks: Vec<usize>,
    continues: Vec<usize>,
    loop_: bool,
    unlabelled: bool,
    labels: Vec<&'a str>,
    depth: usize,
    cleanups: usize,
}

struct Emitter<'a, 's> {
    frame_bindings: FastMap<oxc_syntax::symbol::SymbolId, block_slots::FrameBinding>,
    body: Body,
    bindings: FastMap<oxc_syntax::symbol::SymbolId, u16>,
    scope_bindings: Vec<oxc_syntax::symbol::SymbolId>,
    scopes: &'s EmissionScopes<'s>,
    receiver_register: Option<u16>,
    enumerated_key: Option<&'a str>,
    field_captures: &'s islands::Captures,
    branches: Vec<Branch<'a>>,
    cleanups: Vec<Cleanup<'a>>,
    catch_names: Vec<&'a str>,
    declarations: FastSet<u32>,
    environments: Vec<usize>,
    body_declarations: bool,
    island_sites: FastMap<u32, (u8, u32, u32)>,
    name_indices: name_indices::NameIndices<'a>,
    next: u16,
    strict: bool,
    // Named expressions have a private self-binding that the enclosing Scope
    // does not contain. Reject references rather than resolving the outer name.
    private_name: Option<&'a str>,
    failure: Option<&'static str>,
    last_call: Option<usize>,
    /// Where the flags of a direct eval are, while it is the last instruction.
    last_eval: Option<usize>,
    dynamic_bindings: bool,
    completion_register: Option<u16>,
    actual_register: Option<u16>,
    eval_flags: u16,
    in_parameters: bool,
    with_bindings: bool,
    function_scope_id: Option<oxc_syntax::scope::ScopeId>,
    /// Where the function's text starts (its source descriptor's start), in
    /// bytes: call sites are offsets from it.
    site_anchor: Option<u32>,
    /// Variable sites may cache where their binding is:
    /// no direct eval or `with` here or in any enclosing function, not eval code.
    cached: bool,
    /// Own bindings may be read and written at static slots: cached, and
    /// not a script, eval code or a function with non-simple parameters.
    static_own: bool,
    scope_probe: Option<scope_stats::Probe>,
}

impl<'a> Emitter<'a, '_> {
    fn unsupported<T>(&mut self, reason: &'static str) -> Option<T> {
        self.failure.get_or_insert(reason);
        None
    }
    /// Record the call or construction about to be emitted at `at` (a byte
    /// offset in the source).
    fn call_site(&mut self, at: u32) {
        let offset = self.site_anchor.and_then(|anchor| at.checked_sub(anchor)).unwrap_or(u32::MAX);
        self.body.call_anchor = self.site_anchor;
        self.body.call_sites.push((self.body.code.len() as u32, offset));
    }

    fn return_forwarded_actual(&mut self, call: jawsm::oxc::ActualCall<'a, 'a>) -> Option<()> {
        use jawsm::oxc::ActualCall;
        if let ActualCall::Slice(target, start) = call && let Some((base, kind)) = jawsm::oxc::slice_base(target) {
            if kind == 4 { self.op(Op::Undefined); } else { self.expr(base)?; }
            self.op(Op::ForwardSliceChain);
            self.body.code.push(kind);
            self.body.code.extend(start.to_le_bytes());
            self.op(Op::Return);
            return Some(());
        }
        let (object, method) = match call {
            ActualCall::Apply(object, _) => (object, "apply"),
            ActualCall::Slice(object, _) => (object, "call"),
        };
        self.expr(object)?;
        let target = self.temp()?;
        self.reg_op(Op::Store, target);
        self.name(Op::Get, method);
        match call {
            ActualCall::Apply(_, receiver) => {
                let method = self.temp()?;
                self.reg_op(Op::Store, method);
                self.expr(receiver)?;
                self.reg_op(Op::ForwardActualApply, method);
                self.word(target);
            }
            ActualCall::Slice(_, start) => {
                self.reg_op(Op::ForwardActualSlice, target);
                self.body.code.extend(start.to_le_bytes());
            }
        }
        self.op(Op::Return);
        Some(())
    }

    fn op(&mut self, op: Op) {
        self.last_call = None;
        self.last_eval = None;
        let op = if self.with_bindings { object_env::opcode(op) } else { op };
        let op = if self.body.constructor == 2 {
            match op { Op::This => Op::DerivedThis, Op::SuperBase => Op::DerivedSuperBase, Op::Return => Op::DerivedReturn, _ => op }
        } else { op };
        if self.body.arrow && matches!(op, Op::This | Op::SuperBase | Op::NewTarget | Op::SuperConstructor | Op::SuperCall | Op::SuperCallSpread) {
            self.body.context_ops.push(self.body.code.len() as u32);
        }
        // Whitelist ordinary register operations. An opcode that can consume,
        // capture or forward the original JSArgs must keep the vector entry.
        let window_safe = matches!(op,
            Op::Return | Op::Undefined | Op::Null | Op::True | Op::False | Op::Number | Op::String |
            Op::Load | Op::Store | Op::This | Op::Read | Op::Write | Op::Get | Op::GetKey |
            Op::Call | Op::ProbeLocal | Op::RepeatArgument | Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem | Op::Equal | Op::Throw |
            Op::Jump | Op::JumpFalse | Op::JumpTrue | Op::JumpDefined | Op::NotEqual | Op::LooseEqual |
            Op::LooseNotEqual | Op::Less | Op::LessEqual | Op::Greater | Op::GreaterEqual |
            Op::BitAnd | Op::BitOr | Op::BitXor | Op::Shl | Op::Shr | Op::Ushr | Op::Neg |
            Op::Plus | Op::Not | Op::BitNot | Op::Typeof | Op::TypeofName | Op::TypeofLiteral |
            Op::TestNamedFunction | Op::ApplyStringLiteral | Op::JumpNullish | Op::JumpNotNullish |
            Op::Increment | Op::Decrement |
            Op::Numeric | Op::Int32 | Op::Uint32 | Op::Clear | Op::WriteLocal | Op::ReadCached | Op::ReadSlot |
            Op::IncrementLocal | Op::DecrementLocal | Op::LoadForLess | Op::LoadForGet | Op::LoadForGetKey |
            Op::Object | Op::Array | Op::DefineNamed | Op::DefineKey | Op::Element | Op::Prototype |
            Op::ReferenceKey | Op::PropertyKey | Op::PutNamed | Op::PutNamedSite | Op::PutKey |
            Op::GetRegisterKey | Op::WriteSaved | Op::Resolve | Op::WriteCached |
            Op::ReadFrame | Op::WriteFrame | Op::EnterFrame | Op::LeaveFrame |
            Op::IncrementFrame | Op::DecrementFrame | Op::In | Op::Instanceof);
        if !window_safe {
            self.body.register_inputs.0 = 0;
        } else if matches!(op, Op::This) && self.body.register_inputs.0 == 2 {
            self.body.register_inputs.0 = 1;
        }
        op.emit(&mut self.body.code);
    }
    fn word(&mut self, value: u16) {
        self.body.code.extend(value.to_le_bytes());
    }
    fn reg_op(&mut self, op: Op, register: u16) {
        self.op(op);
        self.word(register);
    }
    fn name_index(&mut self, name: &'a str) -> u32 {
        let next = self.body.names.len() as u32;
        let index = self.name_indices.insert(name, next, &self.body.names);
        if index == next { self.body.names.push(name); }
        index
    }
    fn name(&mut self, op: Op, name: &'a str) {
        self.op(op);
        let index = self.name_index(name);
        self.body.fixups.push(self.body.code.len() as u32);
        self.body.code.extend(index.to_le_bytes());
        if matches!(op, Op::Get | Op::TestNamedFunction) {
            self.body.code.resize(self.body.code.len() + crate::lookups::SITE_BYTES, 0);
        }
    }
    /// A read by name, through a site cache where the chain is static.
    /// A read of `name`, which this function declares (`own`) or not.
    fn read_name(&mut self, name: &'a str, site: Site) {
        if site == Site::Own && self.static_own {
            self.static_site(name, false);
        } else if self.cached && !(site == Site::Capture && self.field_captures.dynamic_enclosing) {
            // A name this function does not declare may gain a binding in an
            // enclosing Scope after the site first ran (an enclosing direct
            // eval or `with`, which a body parsed alone cannot see): such
            // sites stay by name.
            self.cached_site(Op::ReadCached, name, site, false);
        } else {
            self.name(Op::Read, name);
        }
    }
    /// A write of `name` at a cached or static site.
    fn write_name(&mut self, name: &'a str, site: Site) {
        if site == Site::Own && self.static_own {
            self.static_site(name, true);
        } else {
            self.cached_site(Op::WriteCached, name, site, true);
        }
    }
    /// Whether `id` names nothing declared in this function's Scopes.
    fn site_of(&self, id: &IdentifierReference<'a>) -> Site {
        if self.local(id).is_some() { return Site::Own; }
        let symbol = id.reference_id.get().and_then(|reference| self.scopes.get_reference(reference).symbol_id());
        // The catalog numbers each scope's function: one lookup each, not a
        // walk up the scope tree for every reference.
        let owner = |scope: oxc_syntax::scope::ScopeId| self.field_captures.scopes.get(scope.index()).map(|fact| fact.function);
        match (symbol, self.function_scope_id) {
            (None, _) => Site::Capture,
            (Some(symbol), Some(function)) if owner(self.scopes.symbol_scope_id(symbol)).is_none_or(|owner_of| Some(owner_of) != owner(function)) => Site::Capture,
            _ => Site::Inner,
        }
    }
    fn cached_site(&mut self, op: Op, name: &'a str, site: Site, write: bool) {
        let at = self.body.code.len() as u32;
        self.name(op, name);
        self.body.code.extend(0u32.to_le_bytes());
        if site == Site::Capture && let Ok(hops) = u16::try_from(self.heap_depth() + usize::from(self.body.own_scope)) {
            let index = self.name_index(name);
            self.body.capture_sites.push((at, index, hops, write));
        }
    }
    /// A site of a binding this function declares: in an open lexical
    /// environment, `hops` Scopes above `$scope`, at its layout position;
    /// otherwise in `$function_scope`, at its `scope_keys` position once
    /// emission ends (`finish_slots`).
    fn static_site(&mut self, name: &'a str, write: bool) {
        let at = self.body.code.len();
        let index = self.name_index(name);
        self.name(if write { Op::WriteSlot } else { Op::ReadSlot }, name);
        let found = self.environments.iter().rev().filter(|&&index| self.body.layouts[index].frame.is_none()).enumerate().find_map(|(hops, &environment)| {
            let layout = &self.body.layouts[environment];
            layout.bindings.iter().position(|binding| binding.key == index).map(|slot| (hops, slot + 1, layout.bindings[slot].flags))
        });
        match found {
            Some((hops, slot, flags)) if hops < 0xFFFF && slot <= 0xFFFF && !(write && flags & 1 != 0) => {
                self.body.code.extend((hops as u16).to_le_bytes());
                self.body.code.extend((slot as u16).to_le_bytes());
            }
            Some(_) => {
                self.body.code[at] = (if write { Op::WriteCached } else { Op::ReadCached }).primary();
                self.body.code.extend(0u32.to_le_bytes());
            }
            None => {
                self.body.code.extend(0u32.to_le_bytes());
                self.body.slot_sites.push((at as u32, index, write));
            }
        }
    }
    /// Give each function-level static site its final `scope_keys` slot, or
    /// make it a cached site when the keys repeat a name (the runtime keeps
    /// one entry, so later slots would shift), the slot does not fit or a
    /// write meets a constant.
    fn finish_slots(&mut self) {
        let sites = std::mem::take(&mut self.body.slot_sites);
        if sites.is_empty() { return; }
        let mut slots = FastMap::with_capacity_and_hasher(self.body.scope_keys.len(), Default::default());
        let unique = self.body.scope_keys.iter().enumerate().all(|(slot, &key)| slots.insert(key, slot).is_none());
        for (at, index, write) in sites {
            let at = at as usize;
            let slot = slots.get(&index).copied()
                .filter(|&slot| unique && slot < 0xFFFF && !(write && self.body.binding_flags[slot] & 1 != 0));
            match slot {
                Some(slot) => {
                    self.body.code[at] = (if write { Op::WriteVarSlot } else { Op::ReadVarSlot }).primary();
                    self.body.code[at + 5..at + 7].copy_from_slice(&0xFFFFu16.to_le_bytes());
                    self.body.code[at + 7..at + 9].copy_from_slice(&(slot as u16).to_le_bytes());
                }
                None => {
                    self.body.code[at] = (if write { Op::WriteCached } else { Op::ReadCached }).primary();
                    self.body.code[at + 5..at + 9].fill(0);
                }
            }
        }
    }
    /// Whether `symbol` is declared below the script's top level: always
    /// resolvable, never a global binding, so a cached site may resolve
    /// it when it writes rather than before evaluating the value.
    fn inner_symbol(&self, symbol: Option<oxc_syntax::symbol::SymbolId>) -> bool {
        let Some(symbol) = symbol else { return false };
        self.scopes.scope_parent_id(self.scopes.symbol_scope_id(symbol)).is_some()
    }
    fn cached_reference(&self, id: &IdentifierReference<'a>) -> Option<Reference<'a>> {
        if !self.cached { return None; }
        let symbol = self.scopes.get_reference(id.reference_id.get()?).symbol_id();
        self.inner_symbol(symbol).then_some(Reference::Cached(id.name.as_str(), self.site_of(id)))
    }
    fn temp(&mut self) -> Option<u16> {
        let register = self.next;
        self.next = self.next.checked_add(1)?;
        if self.next > 512 {
            return self.unsupported("register limit");
        }
        self.body.registers = self.body.registers.max(self.next);
        Some(register)
    }
    fn binding(&mut self, id: &BindingIdentifier<'a>) -> Option<u16> {
        self.bind_name(id.name.as_str(), id.symbol_id.get()?)
    }
    fn bind_name(&mut self, name: &'a str, symbol: oxc_syntax::symbol::SymbolId) -> Option<u16> {
        if let Some(&register) = self.bindings.get(&symbol) {
            return Some(register);
        }
        // Scope bindings are not temporary registers. In particular the page
        // bootstrap has thousands of captured vars but a small expression
        // working set. Never widen the bounded root table for those vars.
        let register = if self.body.own_scope { 0 } else { self.temp()? };
        self.bindings.insert(symbol, register);
        if self.body.own_scope {
            let key = self.name_index(name);
            self.body.scope_keys.push(key);
            self.body.binding_flags.push(4);
            self.scope_bindings.push(symbol);
        }
        Some(register)
    }
    /// The register of a local read directly (`Load`), if `expr` is one.
    fn register_operand(&self, expr: &Expression<'a>) -> Option<u16> {
        match expr.get_inner_expression() {
            Expression::ThisExpression(_) => self.receiver_register,
            Expression::Identifier(id) if !self.body.own_scope && self.frame_binding(id).is_none() => self.local(id),
            _ => None,
        }
    }
    /// Whether evaluating `expr` cannot change a register local: a literal,
    /// or a frame/register read. A frame read still performs its TDZ check.
    fn pure_operand(&self, expr: &Expression<'a>) -> bool {
        matches!(expr.get_inner_expression(),
            Expression::NumericLiteral(_) | Expression::StringLiteral(_) | Expression::BooleanLiteral(_) | Expression::NullLiteral(_))
            || self.register_operand(expr).is_some()
            || matches!(expr.get_inner_expression(), Expression::Identifier(id) if self.frame_binding(id).is_some())
    }

    /// Immutable receiver slots survive argument evaluation and user code
    /// in a getter. Callers must still evaluate a lexical read for the TDZ.
    fn immutable_receiver(&self, object: &Expression<'a>) -> Option<u16> {
        match object.get_inner_expression() {
            Expression::ThisExpression(_) => self.receiver_register,
            Expression::Identifier(id) => self.frame_binding(id).filter(|b| b.constant).map(|b| b.register),
            _ => None,
        }
    }

    /// A frame binding can supply the eventual left operand directly when
    /// the RHS cannot change its value. Emit its TDZ check in source order.
    fn stable_left(&mut self, left: &'a Expression<'a>, right: &Expression<'a>) -> Option<u16> {
        if let Some(register) = self.immutable_receiver(left) {
            if let Expression::Identifier(id) = left.get_inner_expression() {
                self.frame_op(Op::ReadFrame, self.frame_binding(id)?);
            }
            return Some(register);
        }
        if !self.pure_operand(right) { return None; }
        if let Some(register) = self.register_operand(left) { return Some(register); }
        let Expression::Identifier(id) = left.get_inner_expression() else { return None; };
        let binding = self.frame_binding(id)?;
        self.frame_op(Op::ReadFrame, binding);
        Some(binding.register)
    }
    /// `expr` for its effects only: an update's old value is not kept, and
    /// its increment does its own ToNumeric.
    fn discarded(&mut self, expr: &'a Expression<'a>) -> Option<()> {
        if let Expression::UpdateExpression(u) = expr.get_inner_expression() {
            let reference = self.reference(&u.argument, true)?;
            let increment = u.operator.as_str() == "++";
            if let Reference::Local(register) = reference {
                self.reg_op(if increment { Op::IncrementLocal } else { Op::DecrementLocal }, register);
                return Some(());
            }
            if let Reference::Frame(binding) = reference && !binding.constant {
                self.frame_op(if increment { Op::IncrementFrame } else { Op::DecrementFrame }, binding);
                return Some(());
            }
            self.read_reference(&reference);
            self.op(if increment { Op::Increment } else { Op::Decrement });
            self.write_reference(&reference);
            return Some(());
        }
        self.expr(expr)
    }
    fn local(&self, id: &IdentifierReference<'a>) -> Option<u16> {
        self.scopes
            .get_reference(id.reference_id.get()?)
            .symbol_id()
            .and_then(|symbol| self.bindings.get(&symbol).copied())
    }
    /// A run of `this.name = value` stores (jawsm::oxc::field_run, as a unit's
    /// `oxc_field_run`), around the run's ordinary stores. Registers from
    /// `first`: the values, then `this`'s shape before the run, then `this`.
    /// - FieldRunCheck (slow target, the cache cell: index and state, the
    ///   shape register, the `this` register): unless the run's cache is
    ///   recorded, jumps to the stores, first saving the shape when the
    ///   cache is still to be recorded;
    /// - the values, then FieldRunTry (end target, the cell's address, first
    ///   register, count), which installs them in one step and jumps past
    ///   the run when the cache holds;
    /// - the stores, then FieldRunRecord (the cell's address, the shape
    ///   register, count, the names), which records the cache the first time.
    /// The cell's address is relocated like a jump target. All three take
    /// one shared handler that calls one helper with the pc and the window
    /// (src/tier0/runtime.rs): a call site in the loop costs stack on every
    /// level of recursion.
    fn field_run_begin(&mut self, run: &'a [Statement<'a>]) -> Option<(usize, usize, usize, u16)> {
        let first = self.next;
        for _ in 0..run.len() + 2 { self.temp()?; }
        let before = first + run.len() as u16;
        self.op(Op::This);
        self.reg_op(Op::Store, before + 1);
        let slow = self.jump(Op::FieldRunCheck);
        let cell = self.body.code.len();
        self.body.code.extend(0u64.to_le_bytes());
        self.word(before);
        self.word(before + 1);
        for (index, statement) in run.iter().enumerate() {
            let Statement::ExpressionStatement(s) = statement else { return None };
            let Expression::AssignmentExpression(a) = &s.expression else { return None };
            self.expr(&a.right)?;
            self.reg_op(Op::Store, first + index as u16);
        }
        let end = self.jump(Op::FieldRunTry);
        self.cell_address(cell);
        self.word(first);
        self.body.code.push(run.len() as u8);
        let stores = self.body.code.len();
        self.patch(slow, stores);
        Some((end, cell, stores, first))
    }

    fn field_run_end(&mut self, (end, cell, _, first): (usize, usize, usize, u16), run: &'a [Statement<'a>]) {
        let count = run.len();
        self.op(Op::FieldRunRecord);
        self.cell_address(cell);
        self.word(first + count as u16);
        self.body.code.push(count as u8);
        // The names, for the record's proof.
        for statement in run {
            let Statement::ExpressionStatement(s) = statement else { unreachable!() };
            let Expression::AssignmentExpression(a) = &s.expression else { unreachable!() };
            let AssignmentTarget::StaticMemberExpression(member) = &a.left else { unreachable!() };
            let index = self.name_index(member.property.name.as_str());
            self.body.fixups.push(self.body.code.len() as u32);
            self.body.code.extend(index.to_le_bytes());
        }
        let after = self.body.code.len();
        self.patch(end, after);
        self.next = first;
    }

    /// The address of a word of this record's code, relocated as jump
    /// targets are.
    fn cell_address(&mut self, cell: usize) {
        let at = self.body.code.len();
        self.body.code.extend((cell as u32).to_le_bytes());
        self.body.jumps.push(at as u32);
    }

    /// A branch consumes ToBoolean directly. Removing a leading logical
    /// negation reverses the sense of the branch and evaluates its operand once.
    fn condition_jump(&mut self, mut test: &'a Expression<'a>, mut when_true: bool) -> Option<usize> {
        while let Expression::UnaryExpression(unary) = test.get_inner_expression() {
            if unary.operator.as_str() != "!" { break; }
            when_true = !when_true;
            test = &unary.argument;
        }
        self.expr(test)?;
        Some(self.jump(if when_true { Op::JumpTrue } else { Op::JumpFalse }))
    }

    fn jump(&mut self, op: Op) -> usize {
        self.op(op);
        let at = self.body.code.len();
        self.body.code.extend(0u32.to_le_bytes());
        self.body.jumps.push(at as u32);
        at
    }
    fn patch(&mut self, at: usize, to: usize) {
        self.body.code[at..at + 4].copy_from_slice(&(to as u32).to_le_bytes());
    }
    fn jump_to(&mut self, to: usize) {
        let at = self.jump(Op::Jump);
        self.patch(at, to);
    }
    fn end_branch(&mut self, continue_to: usize) {
        let branch = self.branches.pop().unwrap();
        for at in branch.breaks {
            self.patch(at, self.body.code.len());
        }
        for at in branch.continues {
            self.patch(at, continue_to);
        }
    }
    fn closure(&mut self, span: oxc_span::Span) {
        self.op(Op::Closure);
        self.body.creations.push(Creation { at: self.body.code.len(), start: span.start, end: span.end, environments: self.heap_environments() });
        self.body.code.extend(0u32.to_le_bytes());
    }
    fn island(&mut self, start: u32) -> Option<()> {
        let &(kind, ordinal, end) = self.island_sites.get(&start)?;
        // Statement/declaration initializers borrow the function var Scope in
        // the fourth argument. Expression helpers borrow constructor metadata.
        self.op(if matches!(kind, 11 | 12) { Op::Pattern } else { Op::Closure });
        self.body.islands.push((self.body.code.len(), kind, ordinal, self.heap_environments(), (start, end)));
        self.body.code.extend(0u32.to_le_bytes());
        Some(())
    }
    fn private_op(&mut self, op: Op, name: &str, receiver: Option<u16>) {
        self.op(op);
        if let Some(receiver) = receiver { self.word(receiver); }
        self.body.private_fixups.push((self.body.code.len(), name.into()));
        self.body.code.extend([0; 8]);
    }
    fn function_name(&mut self, name: &'a str) {
        self.op(Op::ApplyStringLiteral);
        // The same spelling also names its binding/property. Reuse that key
        // operand instead of allocating a second UTF-16 literal representation.
        let index = self.name_index(name);
        self.body.fixups.push(self.body.code.len() as u32);
        self.body.code.extend(index.to_le_bytes());
        let length = if name.is_ascii() { name.len() } else { name.encode_utf16().count() };
        self.body.code.extend((length as u32).to_le_bytes());
    }
    fn anonymous(expr: &Expression<'_>) -> bool {
        match expr {
            Expression::FunctionExpression(f) => f.id.is_none(),
            Expression::ArrowFunctionExpression(_) => true,
            Expression::ParenthesizedExpression(p) => Self::anonymous(&p.expression),
            _ => false,
        }
    }
    fn named_expr(&mut self, expr: &'a Expression<'a>, name: &'a str) -> Option<()> {
        // Naming a class must precede its static initialization. Other naming
        // contexts use complete native declaration/object/assignment islands.
        if self.field_captures.direct {
            if let Expression::ParenthesizedExpression(p) = expr { return self.named_expr(&p.expression, name); }
            if let Expression::ClassExpression(class) = expr { return self.direct_class(class, Some(name)); }
        }
        if islands::anonymous_class(expr) { return self.unsupported("class named pattern context"); }
        self.expr(expr)?;
        if Self::anonymous(expr) { self.function_name(name); }
        Some(())
    }
    fn captured(&self, symbol: oxc_syntax::symbol::SymbolId) -> bool {
        self.dynamic_bindings || self.scopes.captured(symbol)
    }
    fn enter_lexicals(&mut self, declarations: impl IntoIterator<Item = &'a VariableDeclaration<'a>>, classes: impl IntoIterator<Item = &'a Class<'a>>) -> Option<bool> {
        let layout = self.lexical_layout(declarations, classes)?;
        self.enter_layout(layout)
    }
    fn lexical_layout(&mut self, declarations: impl IntoIterator<Item = &'a VariableDeclaration<'a>>, classes: impl IntoIterator<Item = &'a Class<'a>>) -> Option<LexicalLayout> {
        let mut layout = LexicalLayout { bindings: Vec::new(), captured: false, stats: 2, frame: None };
        for declaration in declarations {
            let flags = match declaration.kind { VariableDeclarationKind::Let => 2, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => 1, VariableDeclarationKind::Var => continue };
            for declarator in &declaration.declarations {
                for id in pattern_names(&declarator.id) {
                    let symbol = id.symbol_id.get()?;
                    self.bindings.insert(symbol, 0);
                    if self.scope_probe.as_ref().is_some_and(|probe| !probe.initialized_before_uses(symbol, declarator.span.end)) { layout.stats = 0; }
                    let captured = self.captured(symbol);
                    layout.captured |= captured;
                    let key = self.name_index(id.name.as_str());
                    layout.bindings.push(LexicalBinding { key, flags, release: !captured, symbol: symbol.index() as u32 });
                }
            }
        }
        for class in classes {
            let id = class.id.as_ref()?;
            let symbol = id.symbol_id.get()?;
            self.bindings.insert(symbol, 0);
            if self.scope_probe.as_ref().is_some_and(|probe| !probe.initialized_before_uses(symbol, class.span.end)) { layout.stats = 0; }
            let captured = self.captured(symbol);
            layout.captured |= captured;
            let key = self.name_index(id.name.as_str());
            layout.bindings.push(LexicalBinding { key, flags: 2, release: !captured, symbol: symbol.index() as u32 });
        }
        Some(layout)
    }
    fn enter_pattern_scope(&mut self, pattern: &'a BindingPattern<'a>, flags: u32) -> Option<bool> {
        let mut layout = LexicalLayout { bindings: Vec::new(), captured: false, stats: 2, frame: None };
        for id in pattern_names(pattern) {
            let symbol = id.symbol_id.get()?;
            self.bindings.insert(symbol, 0);
            let captured = self.captured(symbol);
            layout.captured |= captured;
            let key = self.name_index(id.name.as_str());
            layout.bindings.push(LexicalBinding { key, flags, release: !captured, symbol: symbol.index() as u32 });
        }
        layout.stats = 0;
        self.enter_layout(layout)
    }
    fn enter_layout(&mut self, mut layout: LexicalLayout) -> Option<bool> {
        if layout.bindings.is_empty() && !layout.captured { return Some(false); }
        let eligible = !layout.captured && !self.dynamic_bindings && !self.with_bindings && self.body.suspension == 0 && !self.in_parameters;
        layout.stats = if scope_stats::enabled() && eligible { layout.stats | 1 } else { 0 };
        self.frame_layout(&mut layout)?;
        let frame = layout.frame;
        let count = layout.bindings.len() as u16;
        let index = self.body.layouts.len();
        self.body.layouts.push(layout);
        self.environments.push(index);
        if let Some(first) = frame {
            self.frame_range(Op::EnterFrame, first, count);
            return Some(true);
        }
        self.op(Op::EnterScope);
        self.body.layout_fixups.push(self.body.code.len() as u32);
        self.body.code.extend((index as u32).to_le_bytes());
        Some(true)
    }
    fn enter_block<I>(&mut self, statements: I) -> Option<bool>
    where I: IntoIterator<Item = &'a Statement<'a>>, I::IntoIter: Clone {
        let statements = statements.into_iter();
        let mut layout = self.lexical_layout(statements.clone().filter_map(|statement| if let Statement::VariableDeclaration(v) = statement { Some(v.as_ref()) } else { None }),
            statements.clone().filter_map(|statement| if let Statement::ClassDeclaration(c) = statement { Some(c.as_ref()) } else { None }))?;
        let functions: Vec<_> = statements.filter_map(statement_function).collect();
        let mut seen = FastSet::new();
        for f in functions.iter().rev() {
            self.declarations.insert(f.span.end | 0x8000_0000);
            let id = f.id.as_ref()?;
            if !seen.insert(id.name.as_str()) { continue; }
            self.bindings.insert(id.symbol_id.get()?, 0);
            let key = self.name_index(id.name.as_str());
            // Block functions can recursively capture their own binding.
            layout.bindings.push(LexicalBinding { key, flags: 2, release: false, symbol: u32::MAX });
            layout.captured = true;
        }
        let entered = self.enter_layout(layout)?;
        seen.clear();
        for f in functions.iter().rev() {
            let id = f.id.as_ref()?;
            if !seen.insert(id.name.as_str()) { continue; }
            self.closure(f.span);
            self.init_lexical(id, 2);
        }
        Some(entered)
    }
    fn annex_binding(&self, function: &Function<'a>) -> Option<oxc_syntax::symbol::SymbolId> {
        if self.strict || function.r#async || function.generator { return None; }
        let name = function.id.as_ref()?.name.as_str();
        if name == "arguments" && self.body.arguments { return None; }
        if self.body.scope_keys.iter().enumerate().any(|(slot, &key)| {
            self.body.binding_flags[slot] & 8 != 0 && &self.body.names[key as usize] == name
        }) { return None; }
        if let Some(key) = self.name_indices.get(name, &self.body.names) {
            let own_block = usize::from(self.declarations.contains(&(function.span.end | 0x8000_0000)));
            if self.environments.iter().take(self.environments.len().saturating_sub(own_block)).any(|&index| {
                self.body.layouts[index].bindings.iter().any(|binding| binding.key == key && binding.flags & 3 != 0)
            }) { return None; }
        }
        let root = self.function_scope_id?;
        let symbol = self.scopes.binding(root, name)?;
        if self.scopes.symbol_flags(symbol).is_block_scoped() { return None; }
        let block = self.scopes.scope_parent_id(function.scope_id.get()?)?;
        for scope in self.scopes.scope_ancestors(block).skip(1).take_while(|&scope| scope != root) {
            if self.scopes.binding(scope, name).is_some_and(|id| self.scopes.symbol_flags(id).is_block_scoped()) { return None; }
        }
        Some(symbol)
    }
    fn leave_scopes(&mut self, count: usize) -> Option<()> {
        let mut heaps = 0;
        for offset in 0..count {
            let layout = &self.body.layouts[self.environments[self.environments.len() - 1 - offset]];
            if let Some(first) = layout.frame {
                let count = layout.bindings.len() as u16;
                if heaps != 0 { self.op(Op::LeaveScope); self.word(heaps); heaps = 0; }
                self.frame_range(Op::LeaveFrame, first, count);
            } else { heaps += 1; }
        }
        if heaps != 0 { self.op(Op::LeaveScope); self.word(heaps); }
        Some(())
    }
    fn leave_block(&mut self, entered: bool) -> Option<()> {
        if entered {
            self.leave_scopes(1)?;
            let index = self.environments.pop()?;
            let layout = &self.body.layouts[index];
            if let Some(first) = layout.frame {
                for binding in &layout.bindings {
                    self.frame_bindings.remove(&oxc_syntax::symbol::SymbolId::from_usize(binding.symbol as usize));
                }
                self.next = first;
            }
        }
        Some(())
    }
    // Handlers use three registers for the prior target, prior slot and Scope.
    // No per-entry guest object or dynamic handler stack is allocated.
    fn handler(&mut self, kind: CleanupKind<'a>) -> Option<(u16, usize)> {
        let slot = self.temp()?;
        self.temp()?;
        self.temp()?;
        self.op(Op::Handler);
        self.word(slot);
        let at = self.body.code.len();
        self.body.code.extend(0u32.to_le_bytes());
        self.body.jumps.push(at as u32);
        self.cleanups.push(Cleanup { slot, depth: self.environments.len(), branches: self.branches.len(), catches: self.catch_names.len(), kind });
        Some((slot, at))
    }
    fn block(&mut self, block: &'a BlockStatement<'a>) -> Option<()> {
        let entered = self.enter_block(block.body.iter())?;
        let resources = self.begin_resources(block.body.iter().filter_map(resources::declaration))?;
        for statement in &block.body { self.statement(statement)?; }
        self.end_resources(resources)?;
        self.leave_block(entered)
    }
    fn end_handler(&mut self, slot: u16) { self.reg_op(Op::EndHandler, slot); }
    fn clear(&mut self, register: u16) { self.reg_op(Op::Clear, register); }
    fn unwind(&mut self, keep: usize, depth: usize) -> Option<()> {
        if self.cleanups.len() == keep { return self.leave_scopes(self.environments.len() - depth); }
        let cleanups = self.cleanups.clone();
        let environments = self.environments.clone();
        while self.cleanups.len() > keep {
            let cleanup = self.cleanups.pop()?;
            self.leave_scopes(self.environments.len() - cleanup.depth)?;
            self.environments.truncate(cleanup.depth);
            self.end_handler(cleanup.slot);
            // An inlined finalizer has its own lexical branch context. Loops
            // inside the protected body cannot capture its break/continue.
            let branches = self.branches.split_off(cleanup.branches);
            let catches = self.catch_names.split_off(cleanup.catches);
            match cleanup.kind {
                CleanupKind::Handler => {},
                CleanupKind::Resources(resources, asynchronous) => self.dispose_resources(resources, asynchronous, false)?,
                CleanupKind::Finally(block) => self.finalizer(block)?,
                CleanupKind::Iterator(iterator) => self.reg_op(Op::IteratorClose, iterator),
                CleanupKind::AsyncIterator(iterator) => self.async_close(iterator, false)?,
                CleanupKind::PatternIterator(iterator, done) => {
                    self.reg_op(Op::Load, done);
                    let exhausted = self.jump(Op::JumpTrue);
                    self.reg_op(Op::IteratorClose, iterator);
                    self.patch(exhausted, self.body.code.len());
                },
            }
            self.branches.extend(branches);
            self.catch_names.extend(catches);
        }
        self.leave_scopes(self.environments.len() - depth)?;
        self.environments = environments;
        self.cleanups = cleanups;
        Some(())
    }
    fn abrupt_return(&mut self) -> Option<()> {
        if self.cleanups.is_empty() { self.op(Op::Return); return Some(()); }
        let mark = self.next;
        let value = self.temp()?;
        self.reg_op(Op::Store, value);
        self.unwind(0, 0)?;
        self.reg_op(Op::Load, value);
        self.op(Op::Return);
        self.next = mark;
        Some(())
    }
    fn finalizer(&mut self, block: &'a BlockStatement<'a>) -> Option<()> {
        let mark = self.next;
        let saved = if let Some(completion) = self.completion_register {
            let saved = self.temp()?;
            self.reg_op(Op::Load, completion); self.reg_op(Op::Store, saved);
            // A jump out of finally skips the restore below. Its completion
            // belongs to the finalizer, independently of the try/catch value.
            self.clear(completion);
            Some((completion, saved))
        } else { None };
        self.block(block)?;
        if let Some((completion, saved)) = saved {
            self.reg_op(Op::Load, saved); self.reg_op(Op::Store, completion); self.clear(saved);
        }
        self.next = mark;
        Some(())
    }
    fn try_statement(&mut self, statement: &'a TryStatement<'a>) -> Option<()> {
        let mark = self.next;
        let finalizer = if let Some(block) = &statement.finalizer {
            Some(self.handler(CleanupKind::Finally(block))?)
        } else { None };
        let catch = if statement.handler.is_some() { Some(self.handler(CleanupKind::Handler)?) } else { None };
        self.block(&statement.block)?;
        if let Some((slot, target)) = catch {
            self.end_handler(slot);
            self.cleanups.pop()?;
            let done = self.jump(Op::Jump);
            self.patch(target, self.body.code.len());
            self.end_handler(slot);
            let catch = statement.handler.as_ref()?;
            let entered = if let Some(param) = &catch.param {
                // Annex B permits sloppy eval declarations across a simple
                // catch parameter, just as the native compiler's Param flag
                // does. Destructured catch bindings remain lexical.
                let flags = if matches!(param.pattern, BindingPattern::BindingIdentifier(_)) { 8 } else { 2 };
                let entered = self.enter_pattern_scope(&param.pattern, flags)?;
                self.target(Target::Binding(&param.pattern, flags as u8))?;
                entered
            } else { false };
            let name = catch.param.as_ref().and_then(|p| if let BindingPattern::BindingIdentifier(id) = &p.pattern { Some(id.name.as_str()) } else { None });
            if let Some(name) = name { self.catch_names.push(name); }
            // Catch replaces the thrown completion, even for an empty block.
            if let Some(slot) = self.completion_register { self.clear(slot); }
            self.block(&catch.body)?;
            if name.is_some() { self.catch_names.pop()?; }
            self.leave_block(entered)?;
            self.patch(done, self.body.code.len());
        }
        if let Some((slot, target)) = finalizer {
            self.end_handler(slot);
            self.cleanups.pop()?;
            self.finalizer(statement.finalizer.as_ref()?)?;
            let done = self.jump(Op::Jump);
            self.patch(target, self.body.code.len());
            self.end_handler(slot);
            let exception = self.temp()?;
            self.reg_op(Op::Store, exception);
            self.finalizer(statement.finalizer.as_ref()?)?;
            self.reg_op(Op::Load, exception);
            self.clear(exception);
            self.op(Op::Throw);
            self.patch(done, self.body.code.len());
        }
        self.next = mark;
        Some(())
    }
    fn async_close(&mut self, iterator: u16, throwing: bool) -> Option<()> {
        let mark = self.next;
        let handler = if throwing { Some(self.handler(CleanupKind::Handler)?) } else { None };
        self.reg_op(Op::Load, iterator); self.op(Op::AsyncIteratorReturn);
        let result = self.temp()?;
        self.reg_op(Op::Store, result); self.op(Op::AsyncIteratorHasResult);
        let absent = self.jump(Op::JumpFalse);
        self.reg_op(Op::Load, result); self.suspend(3)?; self.op(Op::AsyncIteratorResult);
        self.patch(absent, self.body.code.len()); self.clear(result);
        if let Some((slot, on_throw)) = handler {
            self.end_handler(slot); self.cleanups.pop()?;
            let done = self.jump(Op::Jump);
            self.patch(on_throw, self.body.code.len()); self.end_handler(slot);
            self.patch(done, self.body.code.len());
        }
        self.clear(iterator);
        self.next = mark;
        Some(())
    }
    fn for_of(&mut self, statement: &'a ForOfStatement<'a>, labels: &[&'a str]) -> Option<()> {
        let asynchronous = statement.r#await;
        if asynchronous && self.body.suspension & 2 == 0 { return self.unsupported("suspension"); }
        let mark = self.next;
        let declaration = if let ForStatementLeft::VariableDeclaration(v) = &statement.left { Some(v.as_ref()) } else { None };
        // The TDZ environment covers RHS evaluation, but iterator methods run
        // in the outer environment. Each item receives a fresh lexical Scope.
        let entered = self.enter_lexicals(declaration, std::iter::empty())?;
        self.expr(&statement.right)?;
        self.leave_block(entered)?;
        self.op(if asynchronous { Op::AsyncIterator } else { Op::Iterator });
        let iterator = self.temp()?;
        let next = self.temp()?;
        self.reg_op(Op::Store, iterator);
        self.op(Op::IteratorNext);
        self.reg_op(Op::Store, next);
        let start = self.body.code.len();
        self.reg_op(if asynchronous { Op::AsyncIteratorStep } else { Op::IteratorStep }, iterator); self.word(next);
        if asynchronous { self.suspend(3)?; self.op(Op::AsyncIteratorResult); }
        let value = self.temp()?;
        self.reg_op(Op::Store, value);
        self.op(if asynchronous { Op::IteratorResultDone } else { Op::IteratorDone });
        let exhausted = self.jump(Op::JumpTrue);
        if asynchronous { self.reg_op(Op::Load, value); self.op(Op::IteratorValue); self.reg_op(Op::Store, value); }
        let (slot, on_throw) = self.handler(if asynchronous { CleanupKind::AsyncIterator(iterator) } else { CleanupKind::Iterator(iterator) })?;
        let cleanup_depth = self.cleanups.len();
        let depth = self.environments.len();
        let entered = self.enter_lexicals(declaration, std::iter::empty())?;
        let resources = self.begin_resources(declaration)?;
        self.reg_op(Op::Load, value);
        if let Some(v) = declaration { self.add_resource(v.kind)?; }
        self.clear(value);
        if let Some(v) = declaration {
            let d = v.declarations.first()?;
            self.target(Target::Binding(&d.id, match v.kind { VariableDeclarationKind::Var => 4, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => 1, _ => 2 }))?;
        } else {
            self.target(Target::Assignment(statement.left.as_assignment_target()?))?;
        }
        self.branches.push(Branch { breaks: vec![], continues: vec![], loop_: true, unlabelled: true, labels: labels.to_vec(), depth, cleanups: cleanup_depth });
        self.statement(&statement.body)?;
        self.end_resources(resources)?;
        self.leave_block(entered)?;
        let continue_to = self.body.code.len();
        self.end_handler(slot);
        self.cleanups.pop()?;
        self.jump_to(start);
        let branch = self.branches.pop()?;
        for at in branch.continues { self.patch(at, continue_to); }
        // A local break also closes; a local continue does not.
        let break_to = self.body.code.len();
        for at in branch.breaks { self.patch(at, break_to); }
        self.end_handler(slot);
        if asynchronous { self.async_close(iterator, false)?; } else { self.reg_op(Op::IteratorClose, iterator); }
        let done = self.jump(Op::Jump);
        self.patch(on_throw, self.body.code.len());
        self.end_handler(slot);
        self.reg_op(Op::Store, value);
        if asynchronous { self.async_close(iterator, true)?; } else { self.reg_op(Op::IteratorCloseThrow, iterator); }
        self.reg_op(Op::Load, value); self.clear(value);
        self.op(Op::Throw);
        self.patch(exhausted, self.body.code.len());
        self.patch(done, self.body.code.len());
        self.clear(iterator); self.clear(next); self.clear(value);
        self.next = mark;
        Some(())
    }
    fn for_in(&mut self, statement: &'a ForInStatement<'a>, labels: &[&'a str]) -> Option<()> {
        let mark = self.next;
        let declaration = if let ForStatementLeft::VariableDeclaration(v) = &statement.left { Some(v.as_ref()) } else { None };
        // Annex B's sloppy `var x = initializer in object` evaluates the
        // initializer before the RHS, once, even for an empty enumeration.
        if let Some(v) = declaration.filter(|v| v.kind == VariableDeclarationKind::Var) { self.variables(v)?; }
        let entered = self.enter_lexicals(declaration, std::iter::empty())?;
        self.expr(&statement.right)?;
        self.leave_block(entered)?;
        self.op(Op::ForInIterator);
        let iterator = self.temp()?;
        self.reg_op(Op::Store, iterator);
        let start = self.body.code.len();
        self.reg_op(Op::ForInNextOrDone, iterator);
        let exhausted = self.body.code.len();
        self.body.jumps.push(exhausted as u32);
        self.body.code.extend(0u32.to_le_bytes());
        // EnterScope and EnterFrame preserve the accumulator containing the
        // next key. Captured loop bindings still get a fresh scope each time.
        let depth = self.environments.len();
        let entered = self.enter_lexicals(declaration, std::iter::empty())?;
        if let Some(v) = declaration {
            self.target(Target::Binding(&v.declarations.first()?.id, match v.kind { VariableDeclarationKind::Var => 4, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => 1, _ => 2 }))?;
        } else { self.target(Target::Assignment(statement.left.as_assignment_target()?))?; }
        self.branches.push(Branch { breaks: vec![exhausted], continues: vec![], loop_: true, unlabelled: true, labels: labels.to_vec(), depth, cleanups: self.cleanups.len() });
        let binding = match &statement.left {
            ForStatementLeft::VariableDeclaration(v) => match &v.declarations[0].id {
                BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
                _ => None,
            },
            ForStatementLeft::AssignmentTargetIdentifier(id) => Some(id.name.as_str()),
            _ => None,
        };
        let previous_key = std::mem::replace(&mut self.enumerated_key, binding);
        self.statement(&statement.body)?;
        self.enumerated_key = previous_key;
        self.leave_block(entered)?;
        let continue_to = self.body.code.len();
        self.jump_to(start);
        self.end_branch(continue_to);
        self.clear(iterator);
        self.next = mark;
        Some(())
    }
    fn identifier_reference(&mut self, id: &'a IdentifierReference<'a>) -> Option<Reference<'a>> {
        if let Some(binding) = self.frame_binding(id) { return Some(Reference::Frame(binding)); }
        if let Some(register) = self.local(id) {
            if !self.body.own_scope { return Some(Reference::Local(register)); }
        }
        if let Some(reference) = self.cached_reference(id) { return Some(reference); }
        let scope = self.temp()?;
        self.name(Op::Resolve, id.name.as_str()); self.reg_op(Op::Store, scope);
        Some(Reference::Binding(id.name.as_str(), scope))
    }
    fn prepare_target(&mut self, mut target: Target<'a>) -> Option<Prepared<'a>> {
        let mut default = None;
        loop {
            match target {
                Target::Binding(BindingPattern::AssignmentPattern(p), flags) => {
                    let name = match &p.left { BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()), _ => None };
                    default = Some((&p.right, name));
                    target = Target::Binding(&p.left, flags);
                }
                Target::MaybeDefault(AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(p)) => {
                    default = Some((&p.init, jawsm::oxc::inferred_target_name(&p.binding, p.span.start)));
                    target = Target::Assignment(&p.binding);
                }
                Target::MaybeDefault(p) => target = Target::Assignment(p.as_assignment_target()?),
                Target::Identifier(id, init) => { default = init.map(|init| (init, Some(id.name.as_str()))); break; }
                _ => break,
            }
        }
        let reference = match target {
            Target::Assignment(t) => if let Some(t) = t.as_simple_assignment_target() { Some(self.reference(t, false)?) } else { None },
            Target::Identifier(id, _) => Some(self.identifier_reference(id)?),
            Target::Binding(BindingPattern::BindingIdentifier(id), 4) if self.resolve_var_initializer() => {
                let scope = self.temp()?;
                self.name(Op::Resolve, id.name.as_str()); self.reg_op(Op::Store, scope);
                Some(Reference::Binding(id.name.as_str(), scope))
            }
            _ => None,
        };
        Some(Prepared { target, default, reference })
    }
    fn apply_target(&mut self, prepared: Prepared<'a>) -> Option<()> {
        let Prepared { target, default, reference } = prepared;
        if let Some((default, name)) = default {
            let defined = self.jump(Op::JumpDefined);
            if let Some(name) = name { self.named_expr(default, name)?; }
            else { self.expr(default)?; }
            self.patch(defined, self.body.code.len());
        }
        if let Some(reference) = reference { self.write_reference(&reference); return Some(()); }
        match target {
            Target::Binding(BindingPattern::BindingIdentifier(id), flags) => {
                if flags != 4 { self.init_lexical(id, flags); }
                else { self.write_var(id)?; }
            }
            Target::Binding(BindingPattern::ArrayPattern(p), flags) => self.array_pattern(p.elements.iter().map(|p| p.as_ref().map(|p| Target::Binding(p, flags))).collect(), p.rest.as_ref().map(|r| Target::Binding(&r.argument, flags)))?,
            Target::Assignment(AssignmentTarget::ArrayAssignmentTarget(p)) => self.array_pattern(p.elements.iter().map(|p| p.as_ref().map(Target::MaybeDefault)).collect(), p.rest.as_ref().map(|r| Target::Assignment(&r.target)))?,
            Target::Binding(BindingPattern::ObjectPattern(p), flags) => {
                let properties = p.properties.iter().map(|p| {
                    let key = if !p.computed { if let PropertyKey::StaticIdentifier(id) = &p.key { PatternKey::Name(id.name.as_str()) } else { PatternKey::Expression(&p.key) } } else { PatternKey::Expression(&p.key) };
                    (key, Target::Binding(&p.value, flags))
                }).collect();
                self.object_pattern(properties, p.rest.as_ref().map(|r| Target::Binding(&r.argument, flags)))?;
            }
            Target::Assignment(AssignmentTarget::ObjectAssignmentTarget(p)) => {
                let properties = p.properties.iter().map(|p| match p {
                    AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => (PatternKey::Name(p.binding.name.as_str()), Target::Identifier(&p.binding, p.init.as_ref())),
                    AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                        let key = if !p.computed { if let PropertyKey::StaticIdentifier(id) = &p.name { PatternKey::Name(id.name.as_str()) } else { PatternKey::Expression(&p.name) } } else { PatternKey::Expression(&p.name) };
                        (key, Target::MaybeDefault(&p.binding))
                    }
                }).collect();
                self.object_pattern(properties, p.rest.as_ref().map(|r| Target::Assignment(&r.target)))?;
            }
            _ => return self.unsupported("destructuring target"),
        }
        Some(())
    }
    fn target(&mut self, target: Target<'a>) -> Option<()> {
        let mark = self.next;
        let value = self.temp()?; self.reg_op(Op::Store, value);
        let prepared = self.prepare_target(target)?;
        self.reg_op(Op::Load, value); self.clear(value);
        self.apply_target(prepared)?;
        self.next = mark;
        Some(())
    }
    fn array_pattern(&mut self, elements: Vec<Option<Target<'a>>>, rest: Option<Target<'a>>) -> Option<()> {
        let mark = self.next;
        self.op(Op::Iterator);
        let iterator = self.temp()?; self.reg_op(Op::Store, iterator);
        self.op(Op::IteratorNext);
        let next = self.temp()?; self.reg_op(Op::Store, next);
        let done = self.temp()?; self.op(Op::False); self.reg_op(Op::Store, done);
        let (slot, on_throw) = self.handler(CleanupKind::PatternIterator(iterator, done))?;
        for target in elements {
            let item_mark = self.next;
            let prepared = if let Some(target) = target { Some(self.prepare_target(target)?) } else { None };
            self.reg_op(if prepared.is_some() { Op::PatternStep } else { Op::PatternSkip }, iterator); self.word(next); self.word(done);
            if let Some(prepared) = prepared { self.apply_target(prepared)?; }
            self.next = item_mark;
        }
        if let Some(rest) = rest {
            let prepared = self.prepare_target(rest)?;
            self.op(Op::Array); self.body.code.extend(0u32.to_le_bytes());
            let array = self.temp()?; self.reg_op(Op::Store, array);
            let start = self.body.code.len();
            self.reg_op(Op::PatternStep, iterator); self.word(next); self.word(done);
            let item = self.temp()?; self.reg_op(Op::Store, item);
            self.reg_op(Op::Load, done); let exhausted = self.jump(Op::JumpTrue);
            self.reg_op(Op::Load, item); self.clear(item); self.reg_op(Op::Append, array);
            self.jump_to(start);
            self.patch(exhausted, self.body.code.len());
            self.reg_op(Op::Load, array); self.clear(array); self.clear(item);
            self.apply_target(prepared)?;
        }
        self.end_handler(slot); self.cleanups.pop()?;
        self.reg_op(Op::Load, done); let exhausted = self.jump(Op::JumpTrue);
        self.reg_op(Op::IteratorClose, iterator);
        self.patch(exhausted, self.body.code.len());
        let finished = self.jump(Op::Jump);
        self.patch(on_throw, self.body.code.len()); self.end_handler(slot);
        let exception = self.temp()?; self.reg_op(Op::Store, exception);
        self.reg_op(Op::Load, done); let skip_close = self.jump(Op::JumpTrue);
        self.reg_op(Op::IteratorCloseThrow, iterator);
        self.patch(skip_close, self.body.code.len());
        self.reg_op(Op::Load, exception); self.clear(exception); self.op(Op::Throw);
        self.patch(finished, self.body.code.len());
        self.clear(iterator); self.clear(next); self.clear(done);
        self.next = mark;
        Some(())
    }
    fn object_pattern(&mut self, properties: Vec<(PatternKey<'a>, Target<'a>)>, rest: Option<Target<'a>>) -> Option<()> {
        let mark = self.next;
        self.op(Op::RequireObject);
        let object = self.temp()?; self.reg_op(Op::Store, object);
        let excluded = if rest.is_some() {
            self.op(Op::Exclusions); self.body.code.extend((properties.len() as u32).to_le_bytes());
            let excluded = self.temp()?; self.reg_op(Op::Store, excluded); Some(excluded)
        } else { None };
        for (index, (key, target)) in properties.into_iter().enumerate() {
            let item_mark = self.next;
            if excluded.is_none() {
                if let PatternKey::Name(name) = key {
                    let prepared = self.prepare_target(target)?;
                    self.reg_op(Op::Load, object); self.name(Op::Get, name);
                    self.apply_target(prepared)?;
                    self.next = item_mark;
                    continue;
                }
            }
            match key {
                PatternKey::Name(name) => self.string(name.encode_utf16().collect()),
                PatternKey::Expression(key) => self.expr(key.as_expression()?)?,
            }
            self.op(Op::PropertyKey);
            let key = self.temp()?; self.reg_op(Op::Store, key);
            let prepared = self.prepare_target(target)?;
            self.reg_op(Op::Load, key); self.clear(key);
            if let Some(excluded) = excluded { self.reg_op(Op::Exclude, excluded); self.body.code.extend((index as u32).to_le_bytes()); }
            self.reg_op(Op::GetKey, object);
            self.apply_target(prepared)?;
            self.next = item_mark;
        }
        if let Some(rest) = rest {
            let prepared = self.prepare_target(rest)?;
            self.reg_op(Op::ObjectRest, object); self.word(excluded?);
            self.clear(excluded?);
            self.apply_target(prepared)?;
        }
        self.clear(object);
        self.next = mark;
        Some(())
    }
    // Var initializers are assignments through the current lexical
    // environment. In sloppy eval that can include a caller's simple catch
    // parameter. Hoisted function declarations always target the var scope.
    fn resolve_var_initializer(&self) -> bool {
        self.with_bindings || self.field_captures.direct && self.field_captures.eval_code
            && self.function_scope_id == Some(self.scopes.root_scope_id())
    }
    fn write_var(&mut self, id: &'a BindingIdentifier<'a>) -> Option<()> {
        if self.catch_names.contains(&id.name.as_str()) {
            if let Some(binding) = self.frame_name(id.name.as_str()) { self.frame_op(Op::WriteFrame, binding); return Some(()); }
            let mark = self.next;
            let value = self.temp()?; self.reg_op(Op::Store, value);
            let scope = self.temp()?; self.name(Op::Resolve, id.name.as_str()); self.reg_op(Op::Store, scope);
            self.reg_op(Op::Load, value); self.clear(value);
            self.name(Op::Write, id.name.as_str()); self.word(scope); self.clear(scope);
            self.next = mark;
        } else if self.body.own_scope && self.cached && self.inner_symbol(id.symbol_id.get()) {
            self.write_name(id.name.as_str(), Site::Own);
        } else if self.body.own_scope { self.name(Op::WriteVar, id.name.as_str()); }
        else { self.reg_op(Op::Store, *self.bindings.get(&id.symbol_id.get()?)?); }
        Some(())
    }
    /// Initialize a lexical binding of the current environment.
    fn init_lexical(&mut self, id: &'a BindingIdentifier<'a>, flags: u8) {
        if let Some(binding) = id.symbol_id.get().and_then(|symbol| self.frame_bindings.get(&symbol)).copied() {
            self.reg_op(Op::Store, binding.register);
            return;
        }
        if self.cached && self.inner_symbol(id.symbol_id.get()) {
            self.name(Op::InitCached, id.name.as_str());
            self.body.code.push(flags);
            self.body.code.extend(0u32.to_le_bytes());
        } else {
            self.name(Op::InitLexical, id.name.as_str());
            self.body.code.push(flags);
        }
    }
    fn variables(&mut self, v: &'a VariableDeclaration<'a>) -> Option<()> {
        if self.field_captures.direct && islands::variable_island(v) && v.declarations.iter().any(|d| {
            let mut value = d.init.as_ref();
            while let Some(Expression::ParenthesizedExpression(p)) = value { value = Some(&p.expression); }
            matches!(value, Some(Expression::ClassExpression(c)) if self.field_captures.native_classes.contains(&c.span.start))
        }) {
            self.op(Op::Pattern);
            self.body.islands.push((self.body.code.len(), 12, 0, self.heap_environments(), (v.span.start, v.span.end)));
            self.body.code.extend(0u32.to_le_bytes());
            return Some(());
        }
        if !self.field_captures.direct && islands::variable_island(v) {
            if v.kind == VariableDeclarationKind::Var && v.declarations.iter().any(|d| pattern_names(&d.id).iter().any(|id| self.catch_names.contains(&id.name.as_str()))) { return self.unsupported("class catch var context"); }
            if !islands::safe_variable(v) { return self.unsupported("native island context"); }
            return self.island(v.span.start);
        }

        for d in &v.declarations {
            let BindingPattern::BindingIdentifier(id) = &d.id else {
                self.expr(d.init.as_ref()?)?;
                self.target(Target::Binding(&d.id, match v.kind { VariableDeclarationKind::Var => 4, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => 1, _ => 2 }))?;
                continue;
            };
            if let Some(init) = &d.init {
                let reference = if self.resolve_var_initializer() && v.kind == VariableDeclarationKind::Var {
                    let slot = self.temp()?;
                    self.name(Op::Resolve, id.name.as_str()); self.reg_op(Op::Store, slot);
                    Some(slot)
                } else { None };
                self.named_expr(init, id.name.as_str())?;
                self.add_resource(v.kind)?;
                if v.kind != VariableDeclarationKind::Var {
                    let flags = if matches!(v.kind, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing) { 1 } else { 2 };
                    self.init_lexical(id, flags);
                } else if let Some(scope) = reference {
                    self.name(Op::Write, id.name.as_str()); self.word(scope); self.clear(scope);
                } else { self.write_var(id)?; }
            } else if v.kind != VariableDeclarationKind::Var {
                self.op(Op::Undefined);
                let flags = if matches!(v.kind, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing) { 1 } else { 2 };
                self.init_lexical(id, flags);
            }
        }
        Some(())
    }
    fn named_reference(&mut self, object: &'a Expression<'a>, name: &'a str) -> Option<Reference<'a>> {
        let base = self.temp()?;
        if matches!(object, Expression::Super(_)) {
            self.op(Op::SuperBase);
            self.reg_op(Op::Store, base);
            Some(Reference::SuperNamed(name, base))
        } else {
            self.expr(object)?;
            self.reg_op(Op::Store, base);
            Some(Reference::Named(name, base))
        }
    }
    fn reference(
        &mut self,
        target: &'a SimpleAssignmentTarget<'a>,
        read: bool,
    ) -> Option<Reference<'a>> {
        Some(match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                if let Some(binding) = self.frame_binding(id) { return Some(Reference::Frame(binding)); }
                if let Some(reference) = self.cached_reference(id).filter(|_| self.body.own_scope || self.local(id).is_none()) {
                    reference
                } else if let Some(register) = self.local(id) {
                    if self.body.own_scope {
                        let scope = self.temp()?;
                        self.name(Op::Resolve, id.name.as_str());
                        self.reg_op(Op::Store, scope);
                        Reference::Binding(id.name.as_str(), scope)
                    } else {
                        Reference::Local(register)
                    }
                } else {
                    let name = id.name.as_str();
                    if (name == "arguments" && !self.body.own_scope && !self.body.arrow)
                        || !self.field_captures.direct && Some(name) == self.private_name
                    {
                        return self.unsupported("special binding");
                    }
                    let scope = self.temp()?;
                    self.name(Op::Resolve, name);
                    self.reg_op(Op::Store, scope);
                    Reference::Binding(name, scope)
                }
            }
            SimpleAssignmentTarget::StaticMemberExpression(m) if !m.optional => {
                self.named_reference(&m.object, m.property.name.as_str())?
            }
            SimpleAssignmentTarget::ComputedMemberExpression(m) if !m.optional
                && let Some(name) = jawsm::oxc::constant_key(&m.expression) => {
                self.named_reference(&m.object, name)?
            }
            SimpleAssignmentTarget::ComputedMemberExpression(m) if matches!(m.object, Expression::Super(_)) => {
                let key = self.temp()?;
                let base = self.temp()?;
                if self.body.constructor == 2 || self.body.arrow { self.op(Op::This); }
                self.expr(&m.expression)?;
                // GetSuperBase precedes ToPropertyKey and RHS evaluation.
                self.reg_op(Op::Store, key);
                self.op(Op::SuperBase);
                self.reg_op(Op::Store, base);
                if read {
                    self.reg_op(Op::Load, key);
                    self.op(Op::PropertyKey);
                    self.reg_op(Op::Store, key);
                }
                Reference::SuperKey(base, key)
            }
            SimpleAssignmentTarget::ComputedMemberExpression(m) if !m.optional => {
                let receiver = self.temp()?;
                let key = self.temp()?;
                self.expr(&m.object)?;
                self.reg_op(Op::Store, receiver);
                self.expr(&m.expression)?;
                if read {
                    self.reg_op(Op::ReferenceKey, receiver);
                }
                self.reg_op(Op::Store, key);
                Reference::Key(receiver, key, self.is_enumerated_key(&m.expression))
            }
            SimpleAssignmentTarget::PrivateFieldExpression(m) if !m.optional => {
                let receiver = self.temp()?;
                self.expr(&m.object)?;
                self.reg_op(Op::Store, receiver);
                Reference::Private(m.field.name.as_str(), receiver)
            }
            SimpleAssignmentTarget::CallExpression(call)
                if self.field_captures.direct && self.field_captures.eval_code && !call.optional =>
            {
                // Annex B accepts this in sloppy code. Evaluate the call for
                // its effects, then throw before any read, RHS or write.
                let mut shorts = Vec::new();
                self.call(call, &mut shorts)?;
                if !shorts.is_empty() { return self.unsupported("optional assignment target"); }
                self.intrinsic("$fs_annexb_call_assignment_error", &[])?;
                self.op(Op::Throw);
                Reference::InvalidCall
            }
            _ => return self.unsupported("assignment target"),
        })
    }
    fn read_reference(&mut self, reference: &Reference<'a>) {
        match *reference {
            Reference::InvalidCall => {}
            Reference::Local(register) => self.reg_op(Op::Load, register),
            Reference::Frame(binding) => self.frame_op(Op::ReadFrame, binding),
            Reference::Cached(name, site) => self.read_name(name, site),
            Reference::Binding(name, scope) => {
                self.name(Op::ReadReference, name);
                self.word(scope);
            }
            Reference::Named(name, receiver) => {
                self.reg_op(Op::Load, receiver);
                self.name(Op::Get, name);
            }
            Reference::SuperNamed(name, base) => {
                self.name(Op::SuperGetNamed, name); self.word(base);
            }
            Reference::SuperKey(base, key) => {
                self.reg_op(Op::Load, key); self.reg_op(Op::SuperGetKey, base);
            }
            Reference::Private(name, receiver) => self.private_op(Op::PrivateGet, name, Some(receiver)),
            Reference::Key(receiver, key, enumeration) => {
                self.reg_op(Op::Load, key);
                self.reg_op(if enumeration { Op::EnumeratedGet } else { Op::GetKey }, receiver);
            }
        }
    }
    fn put_named(&mut self, name: &'a str, receiver: u16) {
        self.name(Op::PutNamedSite, name);
        self.word(receiver);
        self.body.code.resize(self.body.code.len() + crate::lookups::SITE_BYTES, 0);
    }
    fn write_reference(&mut self, reference: &Reference<'a>) {
        match *reference {
            Reference::InvalidCall => {}
            Reference::Local(register) => self.reg_op(Op::Store, register),
            Reference::Frame(binding) => self.frame_op(if binding.constant { Op::WriteConstFrame } else { Op::WriteFrame }, binding),
            Reference::Cached(name, site) => self.write_name(name, site),
            Reference::Binding(name, scope) => {
                self.name(Op::Write, name);
                self.word(scope);
            }
            Reference::Named(name, receiver) => {
                self.put_named(name, receiver);
            }
            Reference::SuperNamed(name, base) => {
                self.name(Op::SuperPutNamed, name); self.word(base);
            }
            Reference::SuperKey(base, key) => {
                self.reg_op(Op::SuperPutKey, base); self.word(key);
            }
            Reference::Private(name, receiver) => self.private_op(Op::PrivatePut, name, Some(receiver)),
            Reference::Key(receiver, key, enumeration) => {
                self.reg_op(if enumeration { Op::EnumeratedPut } else { Op::PutKey }, receiver);
                self.word(key);
            }
        }
    }
    fn string(&mut self, units: Vec<u16>) {
        self.op(Op::String);
        self.literal_units(units);
    }
    fn equal_literal(&mut self, units: Vec<u16>) {
        // The same operand layout as setting an inferred function name.
        // The tagged length never participates in address relocation.
        self.op(Op::ApplyStringLiteral);
        self.encode_literal(units, 1 << 31);
    }
    fn literal_units(&mut self, units: Vec<u16>) {
        self.encode_literal(units, 0);
    }
    fn encode_literal(&mut self, units: Vec<u16>, tag: u32) {
        self.body.string_fixups.push(self.body.code.len() as u32);
        self.body.code.extend((self.body.strings.len() as u32).to_le_bytes());
        self.body.code.extend((units.len() as u32 | tag).to_le_bytes());
        self.body.strings.push(units);
    }
    fn logical_jump(operator: &str) -> Op {
        match operator { "&&" => Op::JumpFalse, "||" => Op::JumpTrue, "??" => Op::JumpNotNullish, _ => unreachable!() }
    }
    fn chain(&mut self, chain: &'a ChainExpression<'a>, receiver: Option<u16>) -> Option<()> {
        if let Some(receiver) = receiver { self.op(Op::Undefined); self.reg_op(Op::Store, receiver); }
        let mut shorts = Vec::new();
        match &chain.expression {
            ChainElement::StaticMemberExpression(m) => self.named_member(&m.object, m.property.name.as_str(), m.optional, receiver, &mut shorts)?,
            ChainElement::ComputedMemberExpression(m) => self.computed_member(m, receiver, &mut shorts)?,
            ChainElement::CallExpression(c) => self.call(c, &mut shorts)?,
            ChainElement::PrivateFieldExpression(m) => self.private_member(m, receiver, &mut shorts)?,
            _ => return self.unsupported("optional chain context"),
        }
        if !shorts.is_empty() {
            let done = self.jump(Op::Jump);
            for at in shorts { self.patch(at, self.body.code.len()); }
            self.op(Op::Undefined);
            self.patch(done, self.body.code.len());
        }
        Some(())
    }
    // Raw member/call nodes belong to the current chain. A parenthesized
    // expression or nested ChainExpression ends its short-circuit region.
    fn own_projection(&mut self, view: jawsm::intrinsics::own_queries::Projection<'a, 'a>) -> Option<()> {
        use jawsm::intrinsics::own_queries::Tail;
        let base = self.next;
        for _ in 0..6 { self.temp()?; }
        let emit = |emitter: &mut Self, action: u8| {
            if let Expression::StringLiteral(k) = view.key
                && let Some(name) = k.value.as_str().filter(|s| !s.is_empty())
                && action & 127 == 0
            {
                emitter.name(Op::OwnView, name);
            } else {
                emitter.op(Op::OwnView);
                emitter.body.code.extend(0u32.to_le_bytes());
            }
            emitter.body.code.push(action);
            emitter.word(base);
            emitter.body.code.push(view.getter as u8);
        };
        let implicit = !self.with_bindings && matches!(view.call.callee, Expression::Identifier(_));
        self.chain_value(&view.call.callee, (!implicit).then_some(base + 1), &mut Vec::new())?;
        self.reg_op(Op::Store, base);
        self.expr(view.target)?;
        self.reg_op(Op::Store, base + 2);
        if matches!(view.key, Expression::StringLiteral(k) if k.value.as_str().is_some_and(|s| !s.is_empty())) {
            // The runtime reconstructs this literal only on fallback.
        } else {
            self.expr(view.key)?;
            self.reg_op(Op::Store, base + 3);
        }
        emit(self, if implicit {128} else {0});
        let test = match &view.tail {
            Tail::Field => None,
            Tail::Conditional { test, .. } | Tail::Guard { test, .. } => Some(*test),
        };
        if let Some(test) = test {
            self.expr(test)?;
            emit(self, 1);
            let present = self.jump(Op::JumpTrue);
            if let Tail::Conditional { absent, .. } = &view.tail { self.expr(absent)?; }
            else { self.op(Op::False); }
            self.op(Op::Return);
            self.patch(present, self.body.code.len());
        }
        if let Tail::Guard { has, expected, .. } = view.tail {
            let implicit = !self.with_bindings;
            self.chain_value(has, (!implicit).then_some(base + 1), &mut Vec::new())?;
            emit(self, if implicit {131} else {3});
            let compare = self.jump(Op::JumpTrue);
            self.reg_op(Op::Load, base + 4);
            self.op(Op::Return);
            self.patch(compare, self.body.code.len());
            self.expr(expected)?;
            emit(self, 4);
        } else {
            emit(self, 2);
        }
        self.op(Op::Return);
        self.next = base;
        Some(())
    }

    fn chain_value(&mut self, expression: &'a Expression<'a>, receiver: Option<u16>, shorts: &mut Vec<usize>) -> Option<()> {
        let mark = self.next;
        match expression {
            Expression::Identifier(id) if self.with_bindings && receiver.is_some() => {
                let scope = self.temp()?;
                self.name(Op::Resolve, id.name.as_str()); self.reg_op(Op::Store, scope);
                self.reg_op(Op::WithReferenceThis, scope); self.reg_op(Op::Store, receiver?);
                self.name(Op::ReadReference, id.name.as_str()); self.word(scope); self.clear(scope);
            }
            Expression::StaticMemberExpression(m) => self.named_member(&m.object, m.property.name.as_str(), m.optional, receiver, shorts)?,
            Expression::ComputedMemberExpression(m) => self.computed_member(m, receiver, shorts)?,
            Expression::PrivateFieldExpression(m) => self.private_member(m, receiver, shorts)?,
            Expression::CallExpression(c) => {
                if let Some(receiver) = receiver { self.op(Op::Undefined); self.reg_op(Op::Store, receiver); }
                self.call(c, shorts)?;
            }
            Expression::ChainExpression(c) => self.chain(c, receiver)?,
            Expression::ParenthesizedExpression(p) => {
                // Parentheses end the chain but preserve a member Reference.
                self.chain_value(&p.expression, receiver, &mut Vec::new())?;
            }
            _ => {
                if let Some(receiver) = receiver { self.op(Op::Undefined); self.reg_op(Op::Store, receiver); }
                self.expr(expression)?;
            }
        }
        self.next = mark;
        Some(())
    }
    fn private_member(&mut self, m: &'a PrivateFieldExpression<'a>, receiver: Option<u16>, shorts: &mut Vec<usize>) -> Option<()> {
        let receiver = receiver.or_else(|| self.temp())?;
        self.chain_value(&m.object, None, shorts)?;
        if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
        self.reg_op(Op::Store, receiver);
        self.private_op(Op::PrivateGet, m.field.name.as_str(), Some(receiver));
        Some(())
    }
    fn named_member(&mut self, object: &'a Expression<'a>, name: &'a str, optional: bool, receiver: Option<u16>, shorts: &mut Vec<usize>) -> Option<()> {
        if let Some(slot) = self.actual_register && receiver.is_none() && name == "length"
            && jawsm::oxc::actual_identifier(object) {
            self.reg_op(Op::ActualLength, slot);
            return Some(());
        }
        if matches!(object, Expression::Super(_)) {
            if let Some(receiver) = receiver { self.op(Op::This); self.reg_op(Op::Store, receiver); }
            let base = self.temp()?;
            self.op(Op::SuperBase); self.reg_op(Op::Store, base);
            self.name(Op::SuperGetNamed, name); self.word(base);
        } else {
            if !self.with_bindings && receiver.is_none() && !optional && let Some(register) = self.register_operand(object) {
                self.reg_op(Op::LoadForGet, register);
            } else {
                self.chain_value(object, None, shorts)?;
            }
            if optional { shorts.push(self.jump(Op::JumpNullish)); }
            if let Some(receiver) = receiver { self.reg_op(Op::Store, receiver); }
            if receiver.is_some() && matches!(object.get_inner_expression(), Expression::Identifier(id) if id.name == "Object")
                && matches!(name, "create" | "defineProperty" | "defineProperties")
            {
                if name == "defineProperties" { self.op(Op::DefinePropertiesMethod); }
                else {
                    self.op(Op::ObjectMethod);
                    self.body.code.push(u8::from(name == "defineProperty"));
                }
            } else { self.name(Op::Get, name); }
        }
        Some(())
    }
    fn is_enumerated_key(&self, key: &Expression<'_>) -> bool {
        matches!(key.get_inner_expression(), Expression::Identifier(id) if self.enumerated_key == Some(id.name.as_str()))
    }

    fn computed_member(&mut self, m: &'a ComputedMemberExpression<'a>, receiver: Option<u16>, shorts: &mut Vec<usize>) -> Option<()> {
        if let Some(slot) = self.actual_register && receiver.is_none() && jawsm::oxc::actual_identifier(&m.object) {
            self.expr(&m.expression)?;
            self.reg_op(Op::ActualIndex, slot);
            return Some(());
        }
        if let Some(name) = jawsm::oxc::constant_key(&m.expression) {
            return self.named_member(&m.object, name, m.optional, receiver, shorts);
        }
        if matches!(m.object, Expression::Super(_)) {
            if let Some(receiver) = receiver { self.op(Op::This); self.reg_op(Op::Store, receiver); }
            let key = self.temp()?;
            let base = self.temp()?;
            if self.body.constructor == 2 || self.body.arrow { self.op(Op::This); }
            self.expr(&m.expression)?; self.reg_op(Op::Store, key);
            self.op(Op::SuperBase); self.reg_op(Op::Store, base);
            self.reg_op(Op::Load, key); self.op(Op::PropertyKey);
            self.reg_op(Op::SuperGetKey, base);
            return Some(());
        }
        if self.is_enumerated_key(&m.expression) {
            if !self.with_bindings && receiver.is_none() && !m.optional
                && let Some(register) = self.stable_left(&m.object, &m.expression)
            {
                self.expr(&m.expression)?;
                self.reg_op(Op::EnumeratedGet, register);
                return Some(());
            }
            let receiver = receiver.or_else(|| self.temp())?;
            self.chain_value(&m.object, None, shorts)?;
            if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
            self.reg_op(Op::Store, receiver);
            self.expr(&m.expression)?;
            self.reg_op(Op::EnumeratedGet, receiver);
            return Some(());
        }
        if !self.with_bindings && receiver.is_none() && !m.optional && self.pure_operand(&m.expression)
            && let Some(register) = self.register_operand(&m.object)
        {
            if let Some(key) = self.register_operand(&m.expression) {
                self.reg_op(Op::LoadForGetKey, key);
            } else {
                self.expr(&m.expression)?;
            }
            self.reg_op(Op::GetKey, register);
            return Some(());
        }
        if !self.with_bindings && receiver.is_none() && let Some(index) = self.register_operand(&m.expression) {
            self.chain_value(&m.object, None, shorts)?;
            if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
            self.reg_op(Op::GetRegisterKey, index);
            return Some(());
        }
        let receiver = receiver.or_else(|| self.temp())?;
        self.chain_value(&m.object, None, shorts)?;
        if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
        self.reg_op(Op::Store, receiver);
        self.expr(&m.expression)?;
        self.reg_op(Op::GetKey, receiver);
        Some(())
    }
    fn delete_static(&mut self, m: &'a StaticMemberExpression<'a>, shorts: &mut Vec<usize>) -> Option<()> {
        if matches!(m.object, Expression::Super(_)) {
            if self.body.constructor == 2 || self.body.arrow { self.op(Op::This); }
            self.op(Op::DeleteSuper);
            return Some(());
        }
        self.chain_value(&m.object, None, shorts)?;
        if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
        let receiver = self.temp()?;
        self.reg_op(Op::Store, receiver);
        self.name(Op::DeleteNamed, m.property.name.as_str());
        self.word(receiver);
        self.body.code.extend((m.property.name.encode_utf16().count() as u32).to_le_bytes());
        Some(())
    }
    fn delete_computed(&mut self, m: &'a ComputedMemberExpression<'a>, shorts: &mut Vec<usize>) -> Option<()> {
        if matches!(m.object, Expression::Super(_)) {
            // Read derived this before the key expression; never coerce the
            // key or access the superclass while deleting a SuperReference.
            if self.body.constructor == 2 || self.body.arrow { self.op(Op::This); }
            self.expr(&m.expression)?;
            self.op(Op::DeleteSuper);
            return Some(());
        }
        self.chain_value(&m.object, None, shorts)?;
        if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
        let receiver = self.temp()?;
        self.reg_op(Op::Store, receiver);
        self.expr(&m.expression)?;
        self.reg_op(Op::DeleteKey, receiver);
        Some(())
    }
    fn delete(&mut self, expression: &'a Expression<'a>) -> Option<()> {
        match expression {
            Expression::ParenthesizedExpression(p) => self.delete(&p.expression)?,
            Expression::StaticMemberExpression(m) => self.delete_static(m, &mut Vec::new())?,
            Expression::ComputedMemberExpression(m) => self.delete_computed(m, &mut Vec::new())?,
            Expression::Identifier(id) => {
                if self.local(id).is_some() { self.op(Op::False); }
                else { self.name(Op::DeleteName, id.name.as_str()); }
            }
            Expression::ChainExpression(c) => {
                let mut shorts = Vec::new();
                match &c.expression {
                    ChainElement::StaticMemberExpression(m) => self.delete_static(m, &mut shorts)?,
                    ChainElement::ComputedMemberExpression(m) => self.delete_computed(m, &mut shorts)?,
                    ChainElement::CallExpression(call) => { self.call(call, &mut shorts)?; self.op(Op::True); }
                    _ => return self.unsupported("delete reference"),
                }
                let done = self.jump(Op::Jump);
                for at in shorts { self.patch(at, self.body.code.len()); }
                self.op(Op::True);
                self.patch(done, self.body.code.len());
            }
            Expression::PrivateFieldExpression(_) | Expression::Super(_) => return self.unsupported("delete reference"),
            _ => { self.expr(expression)?; self.op(Op::True); }
        }
        Some(())
    }
    fn spread_arguments(&mut self, arguments: &'a [Argument<'a>]) -> Option<u16> {
        self.op(Op::Array); self.body.code.extend(0u32.to_le_bytes());
        let array = self.temp()?;
        self.reg_op(Op::Store, array);
        for argument in arguments {
            if let Argument::SpreadElement(spread) = argument {
                self.expr(&spread.argument)?;
                self.reg_op(Op::Spread, array);
            } else {
                self.expr(argument.as_expression()?)?;
                self.reg_op(Op::Append, array);
            }
        }
        Some(array)
    }
    // Wide literal calls keep one vector root, rather than one register per
    // argument. It survives suspension and nested calls like any other value.
    fn call_arguments(&mut self, arguments: &'a [Argument<'a>]) -> Option<u16> {
        if arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_))) {
            return self.spread_arguments(arguments);
        }
        self.op(Op::ArgumentVector);
        self.body.code.extend(u32::try_from(arguments.len()).ok()?.to_le_bytes());
        let vector = self.temp()?;
        self.reg_op(Op::Store, vector);
        for (index, argument) in arguments.iter().enumerate() {
            self.expr(argument.as_expression()?)?;
            self.reg_op(Op::ArgumentSet, vector);
            self.body.code.extend((index as u32).to_le_bytes());
        }
        Some(vector)
    }
    fn import(&mut self, import: &'a ImportExpression<'a>) -> Option<()> {
        let callee = self.temp()?;
        let receiver = self.temp()?;
        self.name(Op::Read, "__es");
        self.reg_op(Op::Store, receiver);
        self.name(Op::Get, "module_import");
        self.reg_op(Op::Store, callee);
        let first = self.temp()?;
        let source = self.temp()?;
        let with_phase = import.phase == Some(ImportPhase::Source);
        let options = if import.options.is_some() || with_phase { Some(self.temp()?) } else { None };
        let phase = if with_phase { Some(self.temp()?) } else { None };
        self.name(Op::Read, "*referrer*");
        self.reg_op(Op::Store, first);
        self.expr(&import.source)?;
        self.reg_op(Op::Store, source);
        if let Some(slot) = options {
            if let Some(expression) = &import.options { self.expr(expression)?; }
            else { self.op(Op::Undefined); }
            self.reg_op(Op::Store, slot);
        }
        if let Some(slot) = phase {
            self.op(Op::Number);
            self.body.code.extend_from_slice(&16f64.to_le_bytes());
            self.reg_op(Op::Store, slot);
        }
        self.call_site(import.span.start);
        self.op(Op::Call);
        self.word(callee);
        self.word(receiver);
        self.word(first);
        self.body.code.push(2 + u8::from(options.is_some()) + u8::from(phase.is_some()));
        self.body.code.extend([0; 4]);
        Some(())
    }
    fn call(&mut self, c: &'a CallExpression<'a>, shorts: &mut Vec<usize>) -> Option<()> {
        if matches!(c.callee, Expression::Super(_)) { return self.super_call(c); }
        let mut name = &c.callee;
        while let Expression::ParenthesizedExpression(p) = name { name = &p.expression; }
        if self.field_captures.legacy_timers && !c.optional
            && matches!(name, Expression::Identifier(id) if id.name == "setTimeout") {
            if c.arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_))) {
                let arguments = self.spread_arguments(&c.arguments)?;
                self.reg_op(Op::LegacyTimerSpread, arguments);
                self.clear(arguments);
            } else {
                let callback = self.temp()?;
                let duration = self.temp()?;
                if let Some(argument) = c.arguments.first() { self.expr(argument.as_expression()?)?; }
                else { self.op(Op::Undefined); }
                self.reg_op(Op::Store, callback);
                if let Some(argument) = c.arguments.get(1) { self.expr(argument.as_expression()?)?; }
                else { self.op(Op::Undefined); }
                self.reg_op(Op::Store, duration);
                self.reg_op(Op::LegacyTimer, callback);
                self.word(duration);
                self.clear(callback);
                self.clear(duration);
            }
            return Some(());
        }
        let direct = !c.optional && matches!(name, Expression::Identifier(id) if id.name == "eval");
        let site = match name {
            Expression::StaticMemberExpression(member) => member.property.span.start,
            Expression::ComputedMemberExpression(member) => oxc_span::GetSpan::span(&member.expression).start,
            Expression::PrivateFieldExpression(member) => member.field.span.start,
            callee => oxc_span::GetSpan::span(callee).start,
        };
        let wide = c.arguments.len() > 64 || c.arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_)));
        // A bare identifier supplies undefined as its receiver. A with
        // environment, direct eval and spread retain their reference protocols.
        let implicit = !self.with_bindings && !direct && !wide && matches!(name, Expression::Identifier(_));
        // A local callee can remain in its register across argument evaluation
        // only when all the operands are inert. A later argument can reassign it.
        let local_callee = if implicit && !c.optional
            && c.arguments.iter().all(|arg| arg.as_expression().is_some_and(|e| self.pure_operand(e))) {
            self.register_operand(name)
        } else { None };
        let callee = match local_callee { Some(reg) => reg, None => self.temp()? };
        let stable = match name {
            Expression::StaticMemberExpression(m) if !m.optional
                && !matches!(m.object.get_inner_expression(), Expression::Identifier(id) if id.name == "Object")
                => self.immutable_receiver(&m.object).or_else(|| {
                    // An unaliased register survives the property getter.
                    // Arguments may still assign to it, so keep a snapshot
                    // unless every argument is a literal or register read.
                    if self.with_bindings || self.body.own_scope || self.actual_register.is_some()
                        || !c.arguments.iter().all(|arg| arg.as_expression().is_some_and(|e| self.pure_operand(e))) {
                        return None;
                    }
                    self.register_operand(&m.object)
                }),
            _ => None,
        };
        let receiver = if implicit { None } else { Some(stable.or_else(|| self.temp())?) };
        let object_method = match name {
            Expression::StaticMemberExpression(m) if !c.optional && !m.optional
                && matches!(m.object.get_inner_expression(), Expression::Identifier(id) if id.name == "Object") => {
                match (m.property.name.as_str(), c.arguments.len()) {
                    ("defineProperty", 3) => Some((&m.object, 1)),
                    ("defineProperties", 2) => Some((&m.object, 2)),
                    ("create", 2) => Some((&m.object, 0)),
                    ("hasOwn", 2) => Some((&m.object, 3)),
                    ("getOwnPropertyDescriptor", 2) => Some((&m.object, 4)),
                    _ => None,
                }
            }
            _ => None,
        };
        let mut callee_store = None;
        if let Some((object, method)) = object_method {
            self.expr(object)?;
            self.reg_op(Op::ObjectCallee, receiver?);
            self.word(callee);
            self.body.code.push(method);
        } else if local_callee.is_none() {
            self.chain_value(&c.callee, receiver.filter(|_| stable.is_none()), shorts)?;
            if c.optional { shorts.push(self.jump(Op::JumpNullish)); }
            callee_store = Some(self.body.code.len());
            self.reg_op(Op::Store, callee);
        }
        let receiver = receiver.unwrap_or(u16::MAX);
        if wide {
            let arguments = self.call_arguments(&c.arguments)?;
            if !direct { self.call_site(site); }
            self.op(if direct { Op::DirectEvalSpread } else { Op::CallSpread }); self.word(callee); self.word(receiver); self.word(arguments);
            if direct { self.eval_context(); } else { self.body.code.push(0); self.body.code.extend([0; 4]); }
            self.clear(arguments);
            return Some(());
        }
        // Prefix the ordinary call. Its operands, feedback, tail transfer and
        // source position remain the fallback when the callee or guards differ.
        let method = match name {
            Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
            _ => None,
        };
        let literal = if !direct && c.arguments.len() == 3 {
            jawsm::intrinsics::descriptor_literal(c.arguments[2].as_expression()?)
        } else { None };
        let known = literal.and_then(|_| match c.arguments[1].as_expression()? {
            Expression::StringLiteral(text) => text.value.as_str().filter(|key| !key.is_empty()),
            _ => None,
        });
        let query = method.and_then(|name| jawsm::intrinsics::own_query(name, c.arguments.len()));
        let query_key = query.and_then(|_| c.arguments.last()?.as_expression()).and_then(|expr| match expr {
            Expression::StringLiteral(k) => k.value.as_str().filter(|s| !s.is_empty()),
            _ => None,
        });
        let mut query_regs = [u16::MAX; 2];
        let prefix = c.arguments.len().saturating_sub(1);
        let apply = match name {
            Expression::Identifier(id) => id.name == "apply",
            Expression::StaticMemberExpression(m) => m.property.name == "apply",
            _ => false,
        };
        let apply_list = if apply && (prefix == 1 || prefix == 2) {
            c.arguments.last().and_then(|arg| match arg.as_expression()? {
                Expression::ArrayExpression(list) if matches!(list.elements.len(), 1 | 2)
                    && list.elements.iter().all(|e| e.as_expression().is_some()) => Some(list),
                _ => None,
            })
        } else { None };
        // Plain Call only reads its input window. Calls with descriptor/create
        // prefixes own their scratch operands and may overwrite them on a miss.
        let scratch = direct || query.is_some() || literal.is_some() || apply_list.is_some() || matches!(method, Some("create" | "defineProperty" | "defineProperties"));
        let borrowed = (!scratch && !self.with_bindings).then(|| {
            let first = self.register_operand(c.arguments.first()?.as_expression()?)?;
            c.arguments.iter().enumerate().all(|(i, arg)| arg.as_expression()
                .and_then(|e| self.register_operand(e)) == first.checked_add(i as u16)).then_some(first)
        }).flatten();
        let first = borrowed.unwrap_or(self.next);
        if borrowed.is_none() {
            let width = if scratch { c.arguments.len().max(4) } else { c.arguments.len() };
            for _ in 0..width { self.temp()?; }
            let mut filled = 0;
            for (index, argument) in c.arguments.iter().enumerate() {
                if index < filled { continue; }
                if !scratch && !self.with_bindings && let Some(source) = self.register_operand(argument.as_expression()?) {
                    let count = c.arguments[index..].iter().take_while(|arg|
                        arg.as_expression().and_then(|expr| self.register_operand(expr)) == Some(source)
                    ).count();
                    if count >= 2 {
                        self.reg_op(Op::RepeatArgument, source);
                        self.word(first + index as u16);
                        self.body.code.push(count as u8);
                        filled = index + count;
                        continue;
                    }
                }
                if index == prefix {
                    if let Some(list) = apply_list {
                        for (i,element) in list.elements.iter().enumerate() {
                            self.expr(element.as_expression()?)?;
                            self.reg_op(Op::Store, first + (index + i) as u16);
                        }
                        self.op(Op::ApplyLiteral);
                        self.word(callee);
                        self.word(receiver);
                        self.word(first);
                        self.body.code.extend([prefix as u8, list.elements.len() as u8]);
                        break;
                    }
                }
                if index == 1 && known.is_some() || index + 1 == c.arguments.len() && query_key.is_some() { continue; }
                if query.is_some() {
                    let operand = argument.as_expression()?;
                    if c.arguments[index+1..].iter().all(|a| a.as_expression().is_some_and(|e| self.pure_operand(e))) {
                        if let Some(reg) = self.register_operand(operand) {
                            query_regs[index] = reg;
                            continue;
                        }
                        if let Expression::Identifier(id) = operand.get_inner_expression()
                            && let Some(binding) = self.frame_binding(id) {
                            // The call borrows the live frame register. Perform
                            // its TDZ check at the argument's original position.
                            self.frame_op(Op::ReadFrame, binding);
                            query_regs[index] = binding.register;
                            continue;
                        }
                    }
                    query_regs[index] = first + index as u16;
                }
                let expr = if index == 2 { literal.map(|(v, _)| v) } else { None };
                self.expr(expr.unwrap_or(argument.as_expression()?))?;
                // The prefix consumes the last argument from the accumulator.
                // Only its fallback needs that argument in the call registers.
                if !(index == 2 && literal.is_some() || method == Some("create") && c.arguments.len() == 1) {
                    self.reg_op(Op::Store, first + index as u16);
                }
            }
        }
        if let Some((_, recipe)) = literal {
            if let Some(name) = known {
                self.name(if recipe == 0 { Op::TryDefineNamedFixed } else { Op::TryDefineNamedConfigurable }, name);
            } else {
                self.op(if recipe == 0 { Op::TryDefineFixed } else { Op::TryDefineConfigurable });
            }
            if recipe != 0 { self.body.code.extend(recipe.to_le_bytes()); }
        } else if let Some(mode) = query {
            if let Some(key) = query_key {
                self.name(Op::TryOwnQuery, key);
            } else {
                self.op(Op::TryOwnQuery);
                self.body.code.extend(0u32.to_le_bytes());
            }
            self.body.code.push(mode);
            self.body.code.extend([0; 12]);
            self.word(query_regs[0]);
            self.word(query_regs[1]);
        } else { match (method, c.arguments.len(), literal) {
            (Some("create"), 1, _) => self.op(Op::TryCreate),
            (Some("create"), 2, _) => self.op(Op::TryCreateProperties),
            (Some("defineProperties"), 2, _) => self.op(Op::TryDefineProperties),
            (Some("defineProperty"), 3, None) => self.op(Op::TryDefine),
            _ => {}
        }}
        if local_callee.is_some() && !c.arguments.is_empty() && !scratch && !profiling::enabled() && !crate::call_feedback::full_recording() {
            self.reg_op(Op::ProbeLocal, callee);
        }
        let call = self.body.code.len();
        if !direct && let Some(store) = callee_store && store + 3 == call {
            // Same three bytes as Store. The next instruction owns the saved
            // callee register and every argument is already in its window.
            self.body.code[store] = Op::PrimeCallee.primary();
        }
        if !direct { self.call_site(site); }
        self.op(if direct { Op::DirectEval } else { Op::Call });
        if !direct { self.last_call = Some(call); }
        self.word(callee);
        self.word(receiver);
        self.word(first);
        self.body.code.push(c.arguments.len() as u8);
        if direct {
            self.last_eval = Some(self.body.code.len());
            self.eval_context();
        } else { self.body.code.extend([0; 4]); }
        Some(())
    }
    fn eval_context(&mut self) {
        let flags = self.eval_flags | if self.in_parameters {
            512 | if self.body.arrow { 0 } else { 4 }
        } else { 0 };
        self.body.code.extend(flags.to_le_bytes());
        // Empty private-fixup names identify an entire eval name list. Reuse
        // this sparse context vector instead of adding storage to every Body.
        self.body.private_fixups.push((self.body.code.len(), String::new()));
        self.body.code.extend([0; 8]);
    }
    fn super_call(&mut self, c: &'a CallExpression<'a>) -> Option<()> {
        if self.body.constructor != 2 && !self.body.arrow { return self.unsupported("super call context"); }
        let callee = self.temp()?;
        self.op(Op::SuperConstructor); self.reg_op(Op::Store, callee);
        if c.arguments.len() > 64 || c.arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_))) {
            let arguments = self.call_arguments(&c.arguments)?;
            self.call_site(c.span.start);
            self.op(Op::SuperCallSpread); self.word(callee); self.word(0); self.word(arguments); self.body.code.push(0); self.body.code.extend([0; 4]);
            self.clear(arguments);
        } else {
            let first = self.next;
            for _ in &c.arguments { self.temp()?; }
            for (index, argument) in c.arguments.iter().enumerate() {
                self.expr(argument.as_expression()?)?;
                self.reg_op(Op::Store, first + index as u16);
            }
            self.call_site(c.span.start);
            self.op(Op::SuperCall); self.word(callee); self.word(0); self.word(first); self.body.code.push(c.arguments.len() as u8); self.body.code.extend([0; 4]);
        }
        Some(())
    }
    fn typeof_value(&mut self, mut argument: &'a Expression<'a>) -> Option<()> {
        while let Expression::ParenthesizedExpression(p) = argument { argument = &p.expression; }
        if let Expression::Identifier(id) = argument {
            // Annex B can suppress a var binding that semantic
            // resolution still associates with this function.
            // Scope-backed typeof must tolerate its absence;
            // register locals retain their direct-load fast path.
            // A simple parameter exists even when the caller omitted the argument.
            // Its ordinary read already knows the register or Scope slot.
            let parameter = self.static_own && id.reference_id.get()
                .and_then(|r| self.scopes.get_reference(r).symbol_id())
                .is_some_and(|s| self.bindings.contains_key(&s) && self.scopes.parameter(s));
            if self.frame_binding(id).is_some() || parameter {
                self.expr(argument)?;
            } else if self.body.own_scope || self.local(id).is_none() {
                if (id.name == "arguments" && !self.body.own_scope && !self.body.arrow)
                    || !self.field_captures.direct && Some(id.name.as_str()) == self.private_name
                {
                    return self.unsupported("special binding");
                }
                self.name(Op::TypeofName, id.name.as_str());
            } else {
                self.expr(argument)?;
            }
        } else {
            self.expr(argument)?;
        }
        Some(())
    }

    // An ordinary literal is not visible to its value expressions. Stage
    // their results in evaluation order, then publish the compact object once.
    fn shaped_literal(&mut self, object: &'a ObjectExpression<'a>) -> Option<bool> {
        let count = object.properties.len();
        if !(3..=6).contains(&count) { return Some(false); }
        let mut keys = [""; 6];
        let mut hash = 2_166_136_261u32;
        for (i, property) in object.properties.iter().enumerate() {
            let ObjectPropertyKind::ObjectProperty(p) = property else { return Some(false) };
            let PropertyKey::StaticIdentifier(key) = &p.key else { return Some(false) };
            let name = key.name.as_str();
            if p.computed || p.method || p.kind != PropertyKind::Init
                || name == "__proto__" || keys[..i].contains(&name)
                || Self::anonymous(&p.value) { return Some(false); }
            keys[i] = name;
            for unit in name.encode_utf16().map(u32::from).chain([65_536]) {
                hash = (hash ^ unit).wrapping_mul(16_777_619);
            }
        }
        // No expression in an all-register literal can invoke user code,
        // throw on a lexical read or modify an earlier operand.
        if count == 6 && !self.with_bindings {
            let mut regs = [0u16; 6];
            let registers = object.properties.iter().zip(&mut regs).all(|(p, r)| {
                let ObjectPropertyKind::ObjectProperty(p) = p else { return false };
                if let Some(slot) = self.register_operand(&p.value) { *r = slot; true } else { false }
            });
            let first = *regs.iter().min().unwrap();
            if registers && regs.iter().all(|&reg| reg - first < 8) {
                let mut layout = ((hash ^ (hash >> 8) ^ (hash >> 16)) & 255) * 8 + 6;
                layout |= 1 << 31;
                for (i, reg) in regs.into_iter().enumerate() {
                    layout |= u32::from(reg - first) << (11 + 3 * i);
                }
                self.reg_op(Op::BuildLiteral, first);
                self.body.code.extend(layout.to_le_bytes());
                for name in keys {
                    self.body.fixups.push(self.body.code.len() as u32);
                    let key = self.name_index(name);
                    self.body.code.extend(key.to_le_bytes());
                }
                return Some(true);
            }
        }
        let first = self.next;
        for _ in 0..count { self.temp()?; }
        for (i, property) in object.properties.iter().enumerate() {
            let ObjectPropertyKind::ObjectProperty(p) = property else { unreachable!() };
            self.expr(&p.value)?;
            self.reg_op(Op::Store, first + i as u16);
        }
        self.reg_op(Op::BuildLiteral, first);
        let slot = (hash ^ (hash >> 8) ^ (hash >> 16)) & 255;
        self.body.code.extend(((1u32 << 30) | (slot << 3) | count as u32).to_le_bytes());
        for (i, name) in keys.iter().enumerate() {
            let key = if i < count {
                self.body.fixups.push(self.body.code.len() as u32);
                self.name_index(name)
            } else { 0 };
            self.body.code.extend(key.to_le_bytes());
        }
        self.next = first;
        Some(true)
    }

    fn expr(&mut self, expr: &'a Expression<'a>) -> Option<()> {
        let mark = self.next;
        if self.field_captures.direct {
            if let Expression::RegExpLiteral(literal) = expr {
                let pattern = literal.regex.pattern.text.encode_utf16().collect();
                let flags = b"gimsuydv".iter().enumerate().filter_map(|(i, &flag)| (literal.regex.flags.bits() & (1 << i) != 0).then_some(u16::from(flag))).collect();
                self.op(Op::RegExp);
                self.body.regexps.push(RegExpSite { at: self.body.code.len(), pattern, flags });
                self.body.code.extend(0u32.to_le_bytes());
                return Some(());
            }
            if let Expression::ClassExpression(class) = expr { return self.direct_class(class, None); }
        }
        if let Some((value, flags)) = jawsm::intrinsics::descriptor_literal(expr) {
            self.expr(value)?;
            if let Ok(byte) = u8::try_from(flags) {
                self.op(Op::DescriptorLiteral);
                self.body.code.push(byte);
            } else {
                self.op(Op::DescriptorRecipe);
                self.body.code.extend(flags.to_le_bytes());
            }
            self.next = mark;
            return Some(());
        }
        if let Expression::ObjectExpression(object) = expr
            && let Some((layout, fields)) = jawsm::intrinsics::descriptor_bag(object)
        {
            let first = self.next;
            for _ in &fields { self.temp()?; }
            for (i, &(_, value)) in fields.iter().enumerate() {
                self.expr(value)?;
                self.reg_op(Op::Store, first + i as u16);
            }
            self.reg_op(Op::BuildLiteral, first);
            self.body.code.extend(layout.to_le_bytes());
            for i in 0..6 {
                let key = fields.get(i).map_or(0, |&(name, _)| {
                    self.body.fixups.push(self.body.code.len() as u32);
                    self.name_index(name)
                });
                self.body.code.extend(key.to_le_bytes());
            }
            self.next = mark;
            return Some(());
        }
        if let Expression::ObjectExpression(object) = expr && self.shaped_literal(object)? {
            return Some(());
        }
        let direct_object = self.field_captures.direct && matches!(expr, Expression::ObjectExpression(_));
        if islands::expression_kind(expr).is_some_and(|kind| kind != 14 && !(self.field_captures.direct && matches!(kind, 6 | 13)) && !(direct_object && kind == 2)) {
            if !islands::safe(expr) { return self.unsupported("native island context"); }
            return self.island(oxc_span::GetSpan::span(expr).start);
        }
        match expr {
            Expression::StringLiteral(literal) => {
                self.string(literal.value.encode_utf16().collect());
            }
            Expression::TaggedTemplateExpression(t) => {
                if t.quasi.expressions.len() >= 255 { return self.unsupported("call arity"); }
                let callee = self.temp()?;
                let receiver = self.temp()?;
                self.chain_value(&t.tag, Some(receiver), &mut Vec::new())?;
                self.reg_op(Op::Store, callee);
                let first = self.next;
                for _ in 0..(t.quasi.expressions.len() + 1).max(4) { self.temp()?; }
                if self.field_captures.direct {
                    let quasis = t.quasi.quasis.iter().map(|quasi| {
                        let mut raw = Vec::with_capacity(quasi.value.raw.len());
                        let mut previous_cr = false;
                        for character in quasi.value.raw.chars() {
                            if character == '\n' && previous_cr { previous_cr = false; continue; }
                            previous_cr = character == '\r';
                            let mut units = [0; 2];
                            raw.extend_from_slice((if previous_cr { '\n' } else { character }).encode_utf16(&mut units));
                        }
                        (raw, quasi.value.cooked.map(|cooked| cooked.encode_utf16().collect()))
                    }).collect();
                    self.op(Op::Template);
                    self.body.templates.push(TemplateSite { at: self.body.code.len(), start: t.quasi.span.start, quasis });
                    self.body.code.extend(0u32.to_le_bytes());
                } else { self.island(t.span.start)?; }
                self.reg_op(Op::Store, first);
                for (index, expression) in t.quasi.expressions.iter().enumerate() {
                    self.expr(expression)?;
                    self.reg_op(Op::Store, first + 1 + index as u16);
                }
                let call = self.body.code.len();
                self.call_site(t.span.start);
                self.op(Op::Call); self.last_call = Some(call);
                self.word(callee); self.word(receiver); self.word(first);
                self.body.code.push((t.quasi.expressions.len() + 1) as u8); self.body.code.extend([0; 4]);
            }
            Expression::TemplateLiteral(t) => {
                if t.expressions.len() == 1 && t.quasis.iter().all(|q| q.value.cooked.is_some_and(|s| s.is_empty())) {
                    self.expr(&t.expressions[0])?;
                    self.op(Op::ToString);
                    return Some(());
                }
                self.string(t.quasis.first()?.value.cooked?.encode_utf16().collect());
                if !t.expressions.is_empty() {
                    let text = self.temp()?;
                    for (expression, quasi) in t.expressions.iter().zip(t.quasis.iter().skip(1)) {
                        self.reg_op(Op::Store, text);
                        self.expr(expression)?;
                        // Template substitutions use the string hint and reject
                        // symbols before evaluating the next substitution.
                        self.op(Op::ToString);
                        self.reg_op(Op::Add, text);
                        let units: Vec<_> = quasi.value.cooked?.encode_utf16().collect();
                        if !units.is_empty() {
                            self.reg_op(Op::Store, text);
                            self.string(units);
                            self.reg_op(Op::Add, text);
                        }
                    }
                }
            }
            Expression::BigIntLiteral(n) => {
                // Oxc normalizes radix and separators to decimal digits. Reuse
                // static-data placement, without creating a guest String.
                let at = self.body.code.len();
                self.string(n.value.encode_utf16().collect());
                self.body.code[at] = Op::BigInt.primary();
            }
            Expression::NumericLiteral(n) => {
                self.op(Op::Number);
                self.body.code.extend(n.value.to_le_bytes());
            }
            Expression::BooleanLiteral(b) => self.op(if b.value { Op::True } else { Op::False }),
            Expression::NullLiteral(_) => self.op(Op::Null),
            Expression::ThisExpression(_) => self.op(Op::This),
            Expression::NewTarget(_) => self.op(Op::NewTarget),
            Expression::ImportMeta(_) if self.field_captures.module_code => self.name(Op::Read, "*import.meta*"),
            Expression::ImportExpression(import) if self.field_captures.module_code => self.import(import)?,
            Expression::FunctionExpression(f) if self.field_captures.direct || !f.generator && !f.r#async => self.closure(f.span),
            Expression::ArrowFunctionExpression(f) if self.field_captures.direct || !f.r#async => self.closure(f.span),
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                if let Some(slot) = self.actual_register.filter(|_| name == "arguments") {
                    self.reg_op(Op::ActualObject, slot);
                } else if let Some(binding) = self.frame_binding(id) {
                    self.frame_op(Op::ReadFrame, binding);
                } else if let Some(register) = self.local(id) {
                    if self.body.own_scope {
                        self.read_name(name, Site::Own);
                    } else {
                        self.reg_op(Op::Load, register);
                    }
                } else {
                    if (name == "arguments" && !self.body.own_scope && !self.body.arrow)
                        || !self.field_captures.direct && Some(name) == self.private_name
                    {
                        return self.unsupported(if name == "arguments" {
                            "arguments binding"
                        } else {
                            "special binding"
                        });
                    }
                    let site = self.site_of(id);
                    self.read_name(name, site);
                }
            }
            Expression::ParenthesizedExpression(p) => self.expr(&p.expression)?,
            Expression::PrivateFieldExpression(m) => self.private_member(m, None, &mut Vec::new())?,
            Expression::PrivateInExpression(p) => {
                self.expr(&p.right)?;
                self.private_op(Op::PrivateIn, p.left.name.as_str(), None);
            }
            Expression::BinaryExpression(b) if b.operator.as_str()=="in" &&
                matches!(b.left.get_inner_expression(), Expression::StringLiteral(s) if s.value.as_str().is_some_and(|s| !s.is_empty())) => {
                let Expression::StringLiteral(s) = b.left.get_inner_expression() else { unreachable!() };
                self.expr(&b.right)?;
                self.name(Op::QueryIn, s.value.as_str()?);
                self.body.code.extend([0; crate::lookups::SITE_BYTES]);
            }
            Expression::BinaryExpression(b) => {
                if let Some(value) = jawsm::oxc::empty_string_addend(b) {
                    self.expr(value)?;
                    self.op(Op::EmptyStringAdd);
                    return Some(());
                }
                if matches!(b.operator.as_str(), "===" | "!==" | "==" | "!=") {
                    let pair = jawsm::oxc::typeof_literal(&b.left, &b.right)
                        .or_else(|| jawsm::oxc::typeof_literal(&b.right, &b.left));
                    if let Some((argument, kind)) = pair {
                        if let Some((object, name)) = jawsm::oxc::typeof_function_member(argument, kind) {
                            self.expr(object)?;
                            self.name(Op::TestNamedFunction, name);
                            if matches!(b.operator.as_str(), "!=" | "!==") { self.op(Op::Not); }
                            return Some(());
                        }
                        self.typeof_value(argument)?;
                        self.op(Op::TypeofLiteral);
                        let negate = matches!(b.operator.as_str(), "!=" | "!==");
                        self.body.code.push((kind as u8 & 15) | (u8::from(negate) << 4));
                        return Some(());
                    }
                }

                if let Some((operand, text)) = jawsm::oxc::strict_text_operands(b) {
                    self.expr(operand)?;
                    self.equal_literal(text.value.encode_utf16().collect());
                    if b.operator.as_str() == "!==" { self.op(Op::Not); }
                    return Some(());
                }
                let Some(op) = binary_op(b.operator.as_str()) else {
                    return self.unsupported("binary operator");
                };
                // Only a literal zero can be omitted: a computed RHS may
                // mutate the left operand before ToNumeric runs.
                if matches!(op, Op::BitOr | Op::Ushr)
                    && matches!(b.right.get_inner_expression(), Expression::NumericLiteral(n) if n.value == 0.)
                {
                    self.expr(&b.left)?;
                    self.op(if matches!(op, Op::Ushr) { Op::Uint32 } else { Op::Int32 });
                } else if let Some(left) = self.stable_left(&b.left, &b.right) {
                    // The operator reads this register directly. Loading it into
                    // the accumulator here would immediately be undone by the RHS.
                    if matches!(op, Op::Less) && let Some(right) = self.register_operand(&b.right) {
                        self.reg_op(Op::LoadForLess, right);
                    } else {
                        self.expr(&b.right)?;
                    }
                    self.reg_op(op, left);
                } else {
                    self.expr(&b.left)?;
                    let left = self.temp()?;
                    self.reg_op(Op::Store, left);
                    self.expr(&b.right)?;
                    self.reg_op(op, left);
                }
            }
            Expression::SequenceExpression(s) => {
                let (last, rest) = s.expressions.split_last()?;
                for e in rest {
                    self.discarded(e)?;
                }
                self.expr(last)?;
            }
            Expression::ConditionalExpression(c) => {
                let no = self.condition_jump(&c.test, false)?;
                self.expr(&c.consequent)?;
                let done = self.jump(Op::Jump);
                self.patch(no, self.body.code.len());
                self.expr(&c.alternate)?;
                self.patch(done, self.body.code.len());
            }
            Expression::LogicalExpression(l) => {
                self.expr(&l.left)?;
                let done = self.jump(Self::logical_jump(l.operator.as_str()));
                self.expr(&l.right)?;
                self.patch(done, self.body.code.len());
            }
            Expression::UnaryExpression(u) if u.operator.as_str() == "delete" => self.delete(&u.argument)?,
            Expression::UnaryExpression(u) => {
                if u.operator.as_str() == "typeof" {
                    self.typeof_value(&u.argument)?;
                } else {
                    self.expr(&u.argument)?;
                }
                self.op(match u.operator.as_str() {
                    "-" => Op::Neg,
                    "+" => Op::Plus,
                    "!" => Op::Not,
                    "~" => Op::BitNot,
                    "typeof" => Op::Typeof,
                    "void" => Op::Undefined,
                    _ => return self.unsupported("unary operator"),
                });
            }
            Expression::UpdateExpression(u) => {
                let reference = self.reference(&u.argument, true)?;
                self.read_reference(&reference);
                self.op(Op::Numeric);
                let old = self.temp()?;
                if !u.prefix {
                    self.reg_op(Op::Store, old);
                }
                self.op(if u.operator.as_str() == "++" {
                    Op::Increment
                } else {
                    Op::Decrement
                });
                self.write_reference(&reference);
                if !u.prefix {
                    self.reg_op(Op::Load, old);
                }
            }
            Expression::AssignmentExpression(a) => {
                if a.left.as_simple_assignment_target().is_none() && a.operator.as_str() == "=" {
                    self.expr(&a.right)?;
                    let value = self.temp()?; self.reg_op(Op::Store, value);
                    self.target(Target::Assignment(&a.left))?;
                    self.reg_op(Op::Load, value); self.clear(value);
                    self.next = mark;
                    return Some(());
                }
                if matches!(a.operator.as_str(), "??=" | "&&=" | "||=") {
                    let reference = self.reference(a.left.as_simple_assignment_target()?, true)?;
                    self.read_reference(&reference);
                    let done = self.jump(match a.operator.as_str() {
                        "&&=" => Op::JumpFalse,
                        "||=" => Op::JumpTrue,
                        _ => Op::JumpNotNullish,
                    });
                    let name = jawsm::oxc::inferred_target_name(&a.left, a.span.start);
                    if self.field_captures.direct && islands::anonymous_class(&a.right) && let Some(name) = name {
                        self.named_expr(&a.right, name)?;
                    } else { self.expr(&a.right)?; }
                    if Self::anonymous(&a.right) && let Some(name) = name { self.function_name(name); }
                    self.write_reference(&reference);
                    self.patch(done, self.body.code.len());
                    self.next = mark;
                    return Some(());
                }
                // Loading an ordinary register cannot run user code or throw.
                // The two operations can therefore share one cached PutValue
                // site. Keep resolving before the RHS for every other form.
                if a.operator.as_str() == "=" && self.cached && !self.body.own_scope
                    && !self.field_captures.dynamic_enclosing && !self.with_bindings
                    && let Some(SimpleAssignmentTarget::AssignmentTargetIdentifier(dst)) = a.left.as_simple_assignment_target()
                    && self.site_of(dst) == Site::Capture && self.frame_binding(dst).is_none()
                    && dst.name != "arguments" && Some(dst.name.as_str()) != self.private_name
                    && let Some(reg) = self.register_operand(&a.right)
                {
                    self.reg_op(Op::Load, reg);
                    self.write_name(dst.name.as_str(), Site::Capture);
                    self.next = mark;
                    return Some(());
                }
                // Register reads and literals cannot replace the receiver before
                // the store. Other RHS expressions still save it before evaluation.
                if !self.with_bindings && a.operator.as_str() == "="
                    && let Some(SimpleAssignmentTarget::StaticMemberExpression(member)) = a.left.as_simple_assignment_target()
                    && !member.optional && let Some(receiver) = self.stable_left(&member.object, &a.right)
                {
                    self.expr(&a.right)?;
                    self.put_named(member.property.name.as_str(), receiver);
                    self.next = mark;
                    return Some(());
                }
                // Both register operands are independent of a pure RHS.
                // An unknown getter, assignment or computed key still saves
                // the reference before evaluating the RHS.
                if !self.with_bindings && a.operator.as_str() == "=" && self.pure_operand(&a.right)
                    && let Some(SimpleAssignmentTarget::ComputedMemberExpression(member)) = a.left.as_simple_assignment_target()
                    && !member.optional && self.is_enumerated_key(&member.expression)
                    && let Some(receiver) = self.stable_left(&member.object, &member.expression)
                {
                    if let Some(key) = self.stable_left(&member.expression, &a.right) {
                        self.expr(&a.right)?;
                        self.reg_op(Op::EnumeratedPut, receiver);
                        self.word(key);
                        self.next = mark;
                        return Some(());
                    }
                }
                let compound = a.operator.as_str() != "=";
                let op = if compound {
                    let Some(op) = a.operator.as_str().strip_suffix('=').and_then(binary_op) else {
                        return self.unsupported("assignment operator");
                    };
                    Some(op)
                } else {
                    None
                };
                let resolve = self.body.code.len();
                let resolve_fixup = self.body.fixups.len();
                let reference = self.reference(a.left.as_simple_assignment_target()?, compound)?;
                if let Some(op) = op {
                    self.read_reference(&reference);
                    let left = self.temp()?;
                    self.reg_op(Op::Store, left);
                    self.expr(&a.right)?;
                    self.reg_op(op, left);
                } else {
                    let name = jawsm::oxc::inferred_target_name(&a.left, a.span.start);
                    if self.field_captures.direct && islands::anonymous_class(&a.right) && let Some(name) = name {
                        self.named_expr(&a.right, name)?;
                    } else { self.expr(&a.right)?; }
                    if Self::anonymous(&a.right) && let Some(name) = name { self.function_name(name); }
                }
                // A separately parsed function can have a proven outer slot
                // only once it is placed. Keep the pre-RHS resolve until then.
                if !compound && self.cached && !self.field_captures.dynamic_enclosing
                    && let Reference::Binding(name, register) = reference
                    && self.body.code.get(resolve) == Some(&(Op::Resolve.primary()))
                    && let Some(SimpleAssignmentTarget::AssignmentTargetIdentifier(id)) = a.left.as_simple_assignment_target()
                    && self.site_of(id) == Site::Capture
                    && let Ok(hops) = u16::try_from(self.heap_depth() + usize::from(self.body.own_scope))
                    && let Ok(distance) = u16::try_from(self.body.code.len() - resolve)
                {
                    // Keep the eight-byte Resolve/Store footprint for static
                    // capture placement. The paired write owns the name and register.
                    self.body.code[resolve] = Op::ResolveSaved.primary();
                    self.body.code[resolve + 1..resolve + 6].fill(0);
                    self.body.code[resolve + 6..resolve + 8].copy_from_slice(&distance.to_le_bytes());
                    // The paired write owns the name relocation. A fixup is
                    // an independent absolute offset, including in streamed bodies.
                    let removed = self.body.fixups.swap_remove(resolve_fixup);
                    debug_assert_eq!(removed as usize, resolve + 1);
                    let at = self.body.code.len();
                    self.name(Op::WriteSaved, name);
                    self.word(register);
                    self.word(0);
                    let index = self.name_index(name);
                    self.body.capture_sites.push((resolve as u32, index, hops, true));
                    self.body.capture_sites.push((at as u32, index, hops, true));
                } else {
                    self.write_reference(&reference);
                }
            }
            Expression::ObjectExpression(o) => {
                self.op(Op::Object);
                self.body
                    .code
                    .extend((o.properties.len() as u32).to_le_bytes());
                let object = self.temp()?;
                self.reg_op(Op::Store, object);
                for property in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        let ObjectPropertyKind::SpreadProperty(spread) = property else { unreachable!() };
                        self.expr(&spread.argument)?;
                        self.reg_op(Op::ObjectSpread, object);
                        continue;
                    };
                    if property.method || property.kind != PropertyKind::Init {
                        if self.field_captures.direct { self.direct_object_method(property, object)?; continue; }
                        return self.unsupported("object method/accessor");
                    }
                    if !property.computed {
                        if let PropertyKey::StaticIdentifier(key) = &property.key {
                            if key.name == "__proto__" && !property.shorthand {
                                self.expr(&property.value)?;
                                self.reg_op(Op::Prototype, object);
                            } else {
                                self.named_expr(&property.value, key.name.as_str())?;
                                self.name(Op::DefineNamed, key.name.as_str());
                                self.word(object);
                            }
                            continue;
                        }
                    }
                    // String/numeric literal keys also use ToPropertyKey, preserving
                    // UTF-16 surrogate keys and the runtime's canonical key interner.
                    self.expr(property.key.as_expression()?)?;
                    self.op(Op::PropertyKey);
                    let key = self.temp()?;
                    self.reg_op(Op::Store, key);
                    if self.field_captures.direct { self.direct_key_expr(&property.value, key)?; }
                    else { self.expr(&property.value)?; }
                    if Self::anonymous(&property.value) && (property.computed || !matches!(&property.key, PropertyKey::StringLiteral(k) if k.value == "__proto__")) { self.reg_op(Op::FunctionKey, key); }
                    if !property.computed
                        && matches!(&property.key, PropertyKey::StringLiteral(k) if k.value == "__proto__")
                    {
                        self.reg_op(Op::Prototype, object);
                    } else {
                        self.reg_op(Op::DefineKey, object);
                        self.word(key);
                    }
                    // The key is no longer live; avoid one extra root per property.
                    self.next = key;
                }
                self.reg_op(Op::Load, object); self.clear(object);
            }
            Expression::ArrayExpression(a) if a.elements.iter().any(|e| matches!(e, ArrayExpressionElement::SpreadElement(_))) => {
                self.op(Op::Array); self.body.code.extend(0u32.to_le_bytes());
                let array = self.temp()?;
                self.reg_op(Op::Store, array);
                for element in &a.elements {
                    match element {
                        ArrayExpressionElement::Elision(_) => self.reg_op(Op::AppendHole, array),
                        ArrayExpressionElement::SpreadElement(spread) => {
                            self.expr(&spread.argument)?; self.reg_op(Op::Spread, array);
                        }
                        _ => { self.expr(element.as_expression()?)?; self.reg_op(Op::Append, array); }
                    }
                }
                self.reg_op(Op::Load, array); self.clear(array);
            }
            Expression::ArrayExpression(a) => {
                self.op(Op::Array);
                self.body
                    .code
                    .extend((a.elements.len() as u32).to_le_bytes());
                let array = self.temp()?;
                self.reg_op(Op::Store, array);
                for (index, element) in a.elements.iter().enumerate() {
                    if matches!(element, ArrayExpressionElement::Elision(_)) {
                        continue;
                    }
                    let Some(element) = element.as_expression() else {
                        return self.unsupported("array spread");
                    };
                    self.expr(element)?;
                    self.reg_op(Op::Element, array);
                    self.body.code.extend((index as u32).to_le_bytes());
                }
                self.reg_op(Op::Load, array); self.clear(array);
            }
            Expression::ChainExpression(c) => self.chain(c, None)?,
            Expression::ComputedMemberExpression(_) | Expression::StaticMemberExpression(_)
            | Expression::CallExpression(_) => self.chain_value(expr, None, &mut Vec::new())?,
            Expression::NewExpression(c) => {
                let callee = self.temp()?;
                self.expr(&c.callee)?;
                self.reg_op(Op::Store, callee);
                if c.arguments.len() > 64 || c.arguments.iter().any(|a| matches!(a, Argument::SpreadElement(_))) {
                    let arguments = self.call_arguments(&c.arguments)?;
                    self.call_site(c.span.start);
                    self.op(Op::ConstructSpread); self.word(callee); self.word(0); self.word(arguments); self.body.code.push(0); self.body.code.extend([0; 4]);
                    self.clear(arguments);
                    self.next = mark;
                    return Some(());
                }
                let first = self.next;
                for _ in &c.arguments { self.temp()?; }
                for (index, argument) in c.arguments.iter().enumerate() {
                    let Some(argument) = argument.as_expression() else {
                        return self.unsupported("argument spread");
                    };
                    self.expr(argument)?;
                    self.reg_op(Op::Store, first + index as u16);
                }
                // Same compact argument-vector operands as Call; no receiver
                // is read. The runtime validates the constructor after args.
                self.call_site(c.span.start);
                self.op(Op::Construct);
                self.word(callee);
                self.word(0);
                self.word(first);
                self.body.code.push(c.arguments.len() as u8); self.body.code.extend([0; 4]);
            }
            Expression::YieldExpression(y) => {
                if self.body.suspension & 1 == 0 { return self.unsupported("suspension"); }
                if y.delegate { self.delegate(y.argument.as_ref()?)?; self.next = mark; return Some(()); }
                if let Some(value) = &y.argument { self.expr(value)?; } else { self.op(Op::Undefined); }
                self.suspend(if self.body.suspension == 3 { 4 } else { 0 })?;
            }
            Expression::AwaitExpression(a) => {
                if self.body.suspension & 2 == 0 { return self.unsupported("suspension"); }
                self.expr(&a.argument)?;
                self.suspend(3)?;
            }
            _ => return self.unsupported(expression_reason(expr)),
        }
        self.next = mark;
        Some(())
    }
    fn delegate(&mut self, expression: &'a Expression<'a>) -> Option<()> {
        let asynchronous = self.body.suspension == 3;
        self.expr(expression)?;
        self.op(if asynchronous { Op::AsyncIterator } else { Op::Iterator });
        let iterator = self.temp()?;
        let next = self.temp()?;
        let mode = self.temp()?;
        let value = self.temp()?;
        let step = self.temp()?;
        self.reg_op(Op::Store, iterator);
        self.op(Op::IteratorNext); self.reg_op(Op::Store, next);
        self.op(Op::Undefined); self.reg_op(Op::Store, value);
        self.op(Op::False); self.reg_op(Op::Store, mode);
        let start = self.body.code.len();
        self.reg_op(Op::Load, mode);
        let normal = self.jump(Op::JumpFalse);
        self.op(Op::Number); self.body.code.extend(2f64.to_le_bytes());
        self.reg_op(Op::Equal, mode);
        let returning = self.jump(Op::JumpFalse);
        self.reg_op(Op::Load, iterator); self.op(Op::IteratorThrow); self.reg_op(Op::Store, step);
        let has_throw = self.jump(Op::JumpNotNullish);
        if asynchronous {
            self.reg_op(Op::Load, iterator); self.op(Op::AsyncIteratorReturn); self.reg_op(Op::Store, step);
            self.op(Op::AsyncIteratorHasResult);
            let no_close = self.jump(Op::JumpFalse);
            self.reg_op(Op::Load, step); self.suspend(3)?; self.op(Op::AsyncIteratorResult);
            self.patch(no_close, self.body.code.len());
        } else { self.reg_op(Op::IteratorClose, iterator); }
        self.op(Op::MissingThrow);
        self.patch(returning, self.body.code.len());
        self.reg_op(Op::Load, iterator); self.op(Op::IteratorReturn); self.reg_op(Op::Store, step);
        let has_return = self.jump(Op::JumpNotNullish);
        self.reg_op(Op::Load, value);
        if asynchronous { self.suspend(3)?; }
        self.abrupt_return()?;
        self.patch(normal, self.body.code.len());
        self.reg_op(Op::Load, next); self.reg_op(Op::Store, step);
        let call = self.body.code.len();
        self.patch(has_throw, call); self.patch(has_return, call);
        self.reg_op(Op::Load, value);
        self.reg_op(if asynchronous { Op::AsyncIteratorCall } else { Op::IteratorCall }, iterator); self.word(step);
        if asynchronous { self.suspend(3)?; self.op(Op::AsyncIteratorResult); }
        self.reg_op(Op::Store, step);
        self.op(Op::IteratorResultDone);
        let more = self.jump(Op::JumpFalse);
        self.reg_op(Op::Load, step); self.op(Op::IteratorValue); self.reg_op(Op::Store, value);
        self.op(Op::Number); self.body.code.extend(1f64.to_le_bytes()); self.reg_op(Op::Equal, mode);
        let done = self.jump(Op::JumpFalse);
        self.reg_op(Op::Load, value); self.abrupt_return()?;
        self.patch(more, self.body.code.len());
        self.reg_op(Op::Load, step);
        if asynchronous { self.op(Op::IteratorValue); }
        self.clear(step);
        self.op(Op::Suspend); self.body.code.push(if asynchronous { 0 } else { 2 });
        // Delegation receives the completion itself rather than injecting it.
        self.reg_op(Op::Store, value); self.op(Op::ResumeKind); self.reg_op(Op::Store, mode);
        self.jump_to(start);
        self.patch(done, self.body.code.len());
        self.reg_op(Op::Load, value);
        self.clear(iterator); self.clear(next); self.clear(mode); self.clear(value); self.clear(step);
        Some(())
    }
    fn suspend(&mut self, mode: u8) -> Option<()> {
        self.op(Op::Suspend);
        self.body.code.push(mode);
        let returned = self.jump(Op::Resume);
        let normal = self.jump(Op::Jump);
        self.patch(returned, self.body.code.len());
        // A return resumption follows the lexical cleanup stack at this site.
        // Its copied finalizers can suspend again without losing the completion.
        self.abrupt_return()?;
        self.patch(normal, self.body.code.len());
        Some(())
    }
    fn tail_return(&mut self) -> Option<()> {
        // Constructors validate completion; suspended calls cannot tail-transfer.
        if self.body.constructor != 0 { return self.abrupt_return(); }
        if self.body.suspension == 0 {
            if let Some(call) = self.last_call { self.body.code[call] = Op::TailCall.primary(); }
            if let Some(flags) = self.last_eval.filter(|_| self.strict) {
                self.body.code[flags + 1] |= (EVAL_TAIL >> 8) as u8;
            }
        }
        self.op(Op::Return);
        Some(())
    }
    fn returned(&mut self, expression: &'a Expression<'a>) -> Option<()> {
        if self.body.suspension != 0 || !self.cleanups.is_empty() {
            self.expr(expression)?;
            if self.body.suspension == 3 { self.suspend(3)?; }
            return self.abrupt_return();
        }
        match expression {
            Expression::ParenthesizedExpression(p) => self.returned(&p.expression)?,
            Expression::ConditionalExpression(c) => {
                let no = self.condition_jump(&c.test, false)?;
                self.returned(&c.consequent)?;
                self.patch(no, self.body.code.len());
                self.returned(&c.alternate)?;
            }
            Expression::SequenceExpression(s) => {
                let (last, before) = s.expressions.split_last()?;
                for expression in before {
                    self.expr(expression)?;
                }
                self.returned(last)?;
            }
            Expression::LogicalExpression(l) => {
                self.expr(&l.left)?;
                let short = self.jump(Self::logical_jump(l.operator.as_str()));
                self.returned(&l.right)?;
                self.patch(short, self.body.code.len());
                self.op(Op::Return);
            }
            Expression::CallExpression(_) if islands::expression_kind(expression).is_some() => {
                // A native expression helper cannot tail-transfer its caller.
                // Strict proper tail calls keep the complete native function.
                if self.strict { return self.unsupported("native island tail call"); }
                self.expr(expression)?;
                self.op(Op::Return);
            }
            Expression::ChainExpression(chain) if matches!(chain.expression, ChainElement::CallExpression(_)) => {
                let ChainElement::CallExpression(call) = &chain.expression else { unreachable!() };
                let mark = self.next;
                let mut shorts = Vec::new();
                self.call(call, &mut shorts)?;
                self.tail_return()?;
                for at in shorts { self.patch(at, self.body.code.len()); }
                self.op(Op::Undefined);
                self.op(Op::Return);
                self.next = mark;
            }
            Expression::CallExpression(_) | Expression::TaggedTemplateExpression(_) => {
                self.expr(expression)?;
                self.tail_return()?;
            }
            _ => {
                self.expr(expression)?;
                self.op(Op::Return);
            }
        }
        Some(())
    }
    fn statement(&mut self, statement: &'a Statement<'a>) -> Option<()> {
        self.statement_with_labels(statement, &[])
    }
    fn statement_with_labels(&mut self, statement: &'a Statement<'a>, labels: &[&'a str]) -> Option<()> {
        if self.body.code.len() > 8 * 1024 * 1024 { return self.unsupported("bytecode size limit"); }
        if islands::statement_kind(statement).is_some() && islands::safe_statement(statement) {
            return self.island(oxc_span::GetSpan::span(statement).start);
        }
        if let Some(slot) = self.completion_register {
            if matches!(statement, Statement::IfStatement(_) | Statement::WhileStatement(_) | Statement::DoWhileStatement(_)
                | Statement::ForStatement(_) | Statement::ForInStatement(_) | Statement::ForOfStatement(_)
                | Statement::SwitchStatement(_) | Statement::TryStatement(_) | Statement::WithStatement(_)) {
                self.op(Op::Undefined); self.reg_op(Op::Store, slot);
            }
        }
        match statement {
            Statement::LabeledStatement(s) => {
                let mut labels = vec![s.label.name.as_str()];
                let mut body = &s.body;
                while let Statement::LabeledStatement(s) = body {
                    labels.push(s.label.name.as_str());
                    body = &s.body;
                }
                if matches!(body, Statement::WhileStatement(_) | Statement::DoWhileStatement(_) | Statement::ForStatement(_) | Statement::ForOfStatement(_) | Statement::ForInStatement(_)) {
                    self.statement_with_labels(body, &labels)?;
                } else {
                    self.branches.push(Branch { breaks: vec![], continues: vec![], loop_: false, unlabelled: false, labels, depth: self.environments.len(), cleanups: self.cleanups.len() });
                    self.statement(body)?;
                    self.end_branch(0);
                }
            }
            Statement::WithStatement(s) => self.with_statement(s)?,
            Statement::EmptyStatement(_) | Statement::DebuggerStatement(_) => {}
            Statement::ExpressionStatement(s) => {
                if let Some(slot) = self.completion_register {
                    self.expr(&s.expression)?;
                    self.reg_op(Op::Store, slot);
                } else {
                    self.discarded(&s.expression)?;
                }
            },
            Statement::ReturnStatement(s) => {
                if let Some(expr) = &s.argument {
                    self.returned(expr)?;
                } else {
                    self.op(Op::Undefined);
                    self.abrupt_return()?;
                }
            }
            Statement::ThrowStatement(s) => {
                self.expr(&s.argument)?;
                self.op(Op::Throw);
            }
            Statement::VariableDeclaration(v) => self.variables(v)?,
            Statement::BlockStatement(b) => self.block(b)?,
            Statement::IfStatement(s) => {
                let no = self.condition_jump(&s.test, false)?;
                self.statement(&s.consequent)?;
                if let Some(alternate) = &s.alternate {
                    let done = self.jump(Op::Jump);
                    self.patch(no, self.body.code.len());
                    self.statement(alternate)?;
                    self.patch(done, self.body.code.len());
                } else {
                    self.patch(no, self.body.code.len());
                }
            }
            Statement::TryStatement(s) => self.try_statement(s)?,
            Statement::ForOfStatement(s) => self.for_of(s, labels)?,
            Statement::ForInStatement(s) => self.for_in(s, labels)?,
            Statement::WhileStatement(s) => {
                let start = self.body.code.len();
                let done = self.condition_jump(&s.test, false)?;
                self.branches.push(Branch {
                    breaks: vec![done],
                    continues: vec![],
                    loop_: true,
                    unlabelled: true,
                    labels: labels.to_vec(),
                    depth: self.environments.len(), cleanups: self.cleanups.len(),
                });
                self.statement(&s.body)?;
                self.jump_to(start);
                self.end_branch(start);
            }
            Statement::DoWhileStatement(s) => {
                let start = self.body.code.len();
                self.branches.push(Branch {
                    breaks: vec![],
                    continues: vec![],
                    loop_: true,
                    unlabelled: true,
                    labels: labels.to_vec(),
                    depth: self.environments.len(), cleanups: self.cleanups.len(),
                });
                self.statement(&s.body)?;
                let test = self.body.code.len();
                let branch = self.condition_jump(&s.test, true)?;
                self.patch(branch, start);
                self.end_branch(test);
            }
            Statement::ForStatement(s) => {
                let declaration = s.init.as_ref().and_then(|init| if let ForStatementInit::VariableDeclaration(v) = init { Some(v.as_ref()) } else { None });
                let entered = self.enter_lexicals(declaration, std::iter::empty())?;
                let resources = self.begin_resources(declaration)?;
                let clone = entered && declaration.is_some_and(|v| v.kind == VariableDeclarationKind::Let) && self.body.layouts[*self.environments.last()?].captured;
                if let Some(init) = &s.init {
                    if let ForStatementInit::VariableDeclaration(v) = init {
                        self.variables(v)?;
                    } else {
                        self.expr(init.as_expression()?)?;
                    }
                }
                if clone { self.op(Op::CloneScope); }
                let start = self.body.code.len();
                let mut breaks = vec![];
                if let Some(test) = &s.test {
                    breaks.push(self.condition_jump(test, false)?);
                }
                self.branches.push(Branch {
                    breaks,
                    continues: vec![],
                    loop_: true,
                    unlabelled: true,
                    labels: labels.to_vec(),
                    depth: self.environments.len(), cleanups: self.cleanups.len(),
                });
                self.statement(&s.body)?;
                let update = self.body.code.len();
                if clone { self.op(Op::CloneScope); }
                if let Some(update) = &s.update {
                    self.discarded(update)?;
                }
                self.jump_to(start);
                self.end_branch(update);
                self.end_resources(resources)?;
                self.leave_block(entered)?;
            }
            Statement::BreakStatement(s) => {
                let target = self.branches.iter().rposition(|b| s.label.as_ref().map_or(b.unlabelled, |label| b.labels.contains(&label.name.as_str())))?;
                self.unwind(self.branches[target].cleanups, self.branches[target].depth)?;
                let at = self.jump(Op::Jump);
                self.branches[target].breaks.push(at);
            }
            Statement::ContinueStatement(s) => {
                let target = self.branches.iter().rposition(|b| b.loop_ && s.label.as_ref().is_none_or(|label| b.labels.contains(&label.name.as_str())))?;
                self.unwind(self.branches[target].cleanups, self.branches[target].depth)?;
                let at = self.jump(Op::Jump);
                self.branches[target].continues.push(at);
            }
            Statement::SwitchStatement(s) => {
                let mark = self.next;
                self.expr(&s.discriminant)?;
                let value = self.temp()?;
                self.reg_op(Op::Store, value);
                let entered = self.enter_block(s.cases.iter().flat_map(|case| case.consequent.iter()))?;
                if entered { self.body.layouts[*self.environments.last()?].stats &= !2; }
                let mut jumps = Vec::new();
                for (index, case) in s.cases.iter().enumerate() {
                    if let Some(test) = &case.test {
                        if let Expression::StringLiteral(text) = test.get_inner_expression() {
                            self.reg_op(Op::Load, value);
                            self.equal_literal(text.value.encode_utf16().collect());
                        } else {
                            self.expr(test)?;
                            self.reg_op(Op::Equal, value);
                        }
                        jumps.push((index, self.jump(Op::JumpTrue)));
                    }
                }
                let no_match = self.jump(Op::Jump);
                let default = s.cases.iter().position(|c| c.test.is_none());
                self.branches.push(Branch {
                    breaks: vec![],
                    continues: vec![],
                    loop_: false,
                    unlabelled: true,
                    labels: vec![],
                    depth: self.environments.len(), cleanups: self.cleanups.len(),
                });
                for (index, case) in s.cases.iter().enumerate() {
                    let here = self.body.code.len();
                    for &(_, at) in jumps.iter().filter(|(i, _)| *i == index) {
                        self.patch(at, here);
                    }
                    if default == Some(index) {
                        self.patch(no_match, here);
                    }
                    for statement in &case.consequent {
                        self.statement(statement)?;
                    }
                }
                if default.is_none() {
                    self.patch(no_match, self.body.code.len());
                }
                self.end_branch(0);
                self.leave_block(entered)?;
                self.next = mark;
            }
            Statement::ClassDeclaration(c) => {
                if self.field_captures.direct {
                    self.direct_class(c, None)?;
                    self.init_lexical(c.id.as_ref()?, 2);
                    return Some(());
                }
                if !islands::safe_class(c) { return self.unsupported("native island context"); }
                self.island(c.span.start)?;
            }
            Statement::FunctionDeclaration(f) if self.declarations.contains(&f.span.end) => {},
            Statement::FunctionDeclaration(f) => {
                if self.declarations.contains(&(f.span.end | 0x8000_0000)) {
                    if self.annex_binding(f).is_some() {
                        self.name(Op::Read, f.id.as_ref()?.name.as_str());
                        self.name(Op::AnnexB, f.id.as_ref()?.name.as_str());
                    }
                } else {
                    // Annex B if-clause declarations have an implicit block,
                    // including when a lexical/parameter name suppresses the
                    // outer var copy. Recursion captures this private cell.
                    let copy = self.annex_binding(f).is_some();
                    let name = f.id.as_ref()?.name.as_str();
                    let key = self.name_index(name);
                    let entered = self.enter_layout(LexicalLayout {
                        bindings: vec![LexicalBinding { key, flags: 2, release: false, symbol: u32::MAX }], captured: true, stats: 0, frame: None,
                    })?;
                    self.closure(f.span);
                    self.name(Op::InitLexical, name); self.body.code.push(2);
                    if copy { self.name(Op::Read, name); self.name(Op::AnnexB, name); }
                    self.leave_block(entered)?;
                }
            },
            _ => return self.unsupported(statement_reason(statement)),
        }
        Some(())
    }
}

// Annex B labels do not introduce a scope around their function declaration.
// Borrow through the label chain in the existing declaration scans so block
// initialization and function-body hoisting agree with statement emission.
#[inline]
fn statement_function<'a>(mut statement: &'a Statement<'a>) -> Option<&'a Function<'a>> {
    loop {
        match statement {
            Statement::FunctionDeclaration(function) => return Some(function.as_ref()),
            Statement::LabeledStatement(label) => statement = &label.body,
            _ => return None,
        }
    }
}

fn expression_reason(expr: &Expression<'_>) -> &'static str {
    match expr {
        Expression::StringLiteral(_) => "string literal",
        Expression::ObjectExpression(_) => "object literal",
        Expression::ArrayExpression(_) => "array literal",
        Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) => {
            "closure creation"
        }
        Expression::AssignmentExpression(_) => "assignment target/operator",
        Expression::UnaryExpression(_) => "unary operator",
        Expression::UpdateExpression(_) => "update operator",
        Expression::LogicalExpression(_) | Expression::ConditionalExpression(_) => {
            "expression control flow"
        }
        Expression::NewExpression(_) => "construction",
        Expression::ComputedMemberExpression(_) => "computed property",
        Expression::ClassExpression(_) => "class",
        Expression::RegExpLiteral(_) => "regexp",
        Expression::TemplateLiteral(_) | Expression::TaggedTemplateExpression(_) => "template",
        Expression::AwaitExpression(_) | Expression::YieldExpression(_) => "suspension",
        Expression::SequenceExpression(_) => "sequence",
        Expression::CallExpression(_) => "call arity/optional",
        Expression::ChainExpression(_) => "optional chain",
        Expression::PrivateFieldExpression(_) => "private property",
        Expression::NewTarget(_) | Expression::ImportMeta(_) => "meta property",
        Expression::Super(_) => "super",
        Expression::BigIntLiteral(_) => "bigint",
        _ => "other expression",
    }
}
fn statement_reason(statement: &Statement<'_>) -> &'static str {
    match statement {
        Statement::IfStatement(_) => "if",
        Statement::WhileStatement(_)
        | Statement::ForStatement(_)
        | Statement::DoWhileStatement(_) => "loop",
        Statement::ForInStatement(_) | Statement::ForOfStatement(_) => "iteration",
        Statement::BlockStatement(_) => "block",
        Statement::TryStatement(_) => "try/catch/finally",
        Statement::SwitchStatement(_) => "switch",
        Statement::LabeledStatement(_)
        | Statement::BreakStatement(_)
        | Statement::ContinueStatement(_) => "abrupt branch",
        Statement::FunctionDeclaration(_) => "function declaration",
        Statement::ClassDeclaration(_) => "class",
        Statement::VariableDeclaration(_) => "lexical/destructured binding",
        Statement::WithStatement(_) => "with",
        _ => "other statement",
    }
}

// A declaration island borrows lexical state; it cannot introduce a child
// with its own context or observe constructor/suspension metadata.
// Almost every parameter/var here is one identifier. Keep that common case
// on the stack; destructuring retains the declaration-order general collector.
struct PatternNames<'a, 'p> {
    single: Option<&'p BindingIdentifier<'a>>,
    multiple: Vec<&'p BindingIdentifier<'a>>,
}
impl<'a, 'p> PatternNames<'a, 'p> {
    fn iter(&self) -> impl Iterator<Item = &&'p BindingIdentifier<'a>> {
        self.single.iter().chain(self.multiple.iter())
    }
}
impl<'a, 'p> IntoIterator for PatternNames<'a, 'p> {
    type Item = &'p BindingIdentifier<'a>;
    type IntoIter = std::iter::Chain<std::option::IntoIter<Self::Item>, std::vec::IntoIter<Self::Item>>;
    fn into_iter(self) -> Self::IntoIter { self.single.into_iter().chain(self.multiple) }
}
fn pattern_names<'a, 'p>(pattern: &'p BindingPattern<'a>) -> PatternNames<'a, 'p> {
    if let BindingPattern::BindingIdentifier(id) = pattern {
        return PatternNames { single: Some(id), multiple: Vec::new() };
    }
    fn collect<'a, 'p>(pattern: &'p BindingPattern<'a>, names: &mut Vec<&'p BindingIdentifier<'a>>) {
        match pattern {
            BindingPattern::BindingIdentifier(id) => names.push(id),
            BindingPattern::AssignmentPattern(p) => collect(&p.left, names),
            BindingPattern::ObjectPattern(p) => {
                for property in &p.properties { collect(&property.value, names); }
                if let Some(rest) = &p.rest { collect(&rest.argument, names); }
            }
            BindingPattern::ArrayPattern(p) => {
                for element in p.elements.iter().flatten() { collect(element, names); }
                if let Some(rest) = &p.rest { collect(&rest.argument, names); }
            }
        }
    }
    let mut names = Vec::new(); collect(pattern, &mut names);
    PatternNames { single: None, multiple: names }
}

/// oxc owns the complete AST and scope pass; emitted bytecode owns no AST data.
struct FunctionInput<'a> {
    statements: Option<&'a [Statement<'a>]>,
    params: &'a FormalParameters<'a>,
    body: Option<&'a FunctionBody<'a>>,
    expression: Option<&'a Expression<'a>>,
    span: oxc_span::Span,
    scope_id: Option<oxc_syntax::scope::ScopeId>,
    private_name: Option<&'a str>,
    arrow: bool,
    suspension: u8,
    constructor: u8,
    completion: bool,
    plan: bool,
    script: bool,
}
pub(crate) struct EvalBody {
    pub function: u32,
    pub expression: bool,
    pub body: Body,
}

/// Callable evals with creation recipes reuse the checked Oxc owner.
/// No source copies, secondary parse or compatibility scope graph are needed.
pub(crate) fn eval_bodies<'a>(program: &Program<'a>, scopes: &oxc_semantic::Scoping, catalog: &crate::function_catalog::FunctionCatalog) -> Option<Vec<EvalBody>> {
    use oxc_ast_visit::Visit;
    use crate::function_catalog::Kind;
    if catalog.functions.iter().skip(1).any(|f|
        !matches!(f.kind, Kind::Function | Kind::Arrow | Kind::Method | Kind::Getter | Kind::Setter | Kind::BaseConstructor | Kind::DerivedConstructor)
            || f.asynchronous || f.direct_eval || f.with || f.super_property
            || f.super_call && f.kind != Kind::DerivedConstructor
            || catalog.scopes[f.scope as usize].in_with) {
        return None;
    }
    // Class islands currently borrow an ordinary receiver/metadata frame.
    // Keep lexical new.target owners with class islands on the general path
    // until those islands can borrow the same lexical cell as child creators.
    if !catalog.classes.is_empty() && catalog.functions.iter().any(|f| f.kind == Kind::Arrow && f.new_target) {
        return None;
    }
    if catalog.functions.len() == 1 { return Some(Vec::new()); }
    let mut collect = EvalBodies { scopes, catalog, bodies: Vec::with_capacity(catalog.functions.len() - 1), failed: false };
    collect.visit_program(program);
    // Every callable must be represented before any IR changes. Outlined
    // children keep their own interpreter body and promotion descriptor.
    (!collect.failed && collect.bodies.len() + 1 == catalog.functions.len()).then_some(collect.bodies)
}

/// Native eval roots retain independent interpreted function trees. Each
/// tree is admitted completely. Module class declarations can also retain
/// native setup while independent, context-free instance methods use tier 0.
pub(crate) fn eval_tree_bodies<'a>(program: &Program<'a>, scopes: &oxc_semantic::Scoping, catalog: &crate::function_catalog::FunctionCatalog) -> Option<Vec<EvalBody>> {
    use oxc_ast_visit::Visit;
    use crate::function_catalog::Kind;
    if !catalog.functions.iter().skip(1).any(|f| f.parent == Some(0)
        && matches!(f.kind, Kind::Function | Kind::Arrow | Kind::Method | Kind::Getter | Kind::Setter) && !f.asynchronous && !f.direct_eval
        && !f.with && !f.super_property && !f.super_call && !catalog.scopes[f.scope as usize].in_with) {
        return None;
    }
    let mut blocked = vec![false; catalog.functions.len()];
    for index in (1..catalog.functions.len()).rev() {
        let f = &catalog.functions[index];
        blocked[index] |= !matches!(f.kind, Kind::Function | Kind::Arrow | Kind::Method | Kind::Getter | Kind::Setter | Kind::BaseConstructor | Kind::DerivedConstructor)
            || f.asynchronous || f.direct_eval || f.with || f.super_property
            || f.super_call && f.kind != Kind::DerivedConstructor
            || !catalog.classes.is_empty() && f.kind == Kind::Arrow && f.new_target
            || catalog.scopes[f.scope as usize].in_with;
        if blocked[index] && let Some(parent) = f.parent { blocked[parent as usize] = true; }
    }
    struct Roots<'s> {
        collect: EvalBodies<'s>,
        blocked: &'s [bool],
    }
    impl<'a> Visit<'a> for Roots<'_> {
        fn visit_class(&mut self, class: &Class<'a>) {
            // Keep class construction, inheritance and key evaluation native.
            // A method-only declaration has no field hooks or private environment.
            let catalog = self.collect.catalog;
            if !catalog.module_code || class.r#type != ClassType::ClassDeclaration
                || !class.decorators.is_empty()
                || class.body.body.iter().any(|element| !matches!(element,
                    ClassElement::MethodDefinition(method) if method.decorators.is_empty()
                        && !method.computed && matches!(method.key, PropertyKey::StaticIdentifier(_))))
            {
                return;
            }
            for element in &class.body.body {
                let ClassElement::MethodDefinition(method) = element else { continue };
                if method.r#static || method.kind != MethodDefinitionKind::Method { continue; }
                let owner = catalog.scopes[method.value.scope_id.get().unwrap().index()].function as usize;
                let f = &catalog.functions[owner];
                // Only leaf methods. The ordinary root checks reject super,
                // async and dynamic scope, and the module linker retains trees
                // writing imports. Nested closures keep their native owner.
                if f.kind != Kind::Method || !f.strict || !f.simple_parameters || f.new_target
                    || catalog.functions.get(owner + 1).is_some_and(|next| next.start.byte < f.end.byte)
                {
                    continue;
                }
                let start = self.collect.bodies.len();
                self.visit_function(&method.value, method.kind.scope_flags());
                if self.collect.bodies.get(start).is_some_and(|b| b.body.needs_creations()) {
                    self.collect.bodies.truncate(start);
                }
            }
        }
        fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
            let owner = self.collect.catalog.scopes[function.scope_id.get().unwrap().index()].function;
            if self.collect.catalog.functions[owner as usize].parent != Some(0) || self.blocked[owner as usize] { return; }
            let start = self.collect.bodies.len();
            self.collect.visit_arrow_function_expression(function);
            if self.collect.failed {
                self.collect.bodies.truncate(start);
                self.collect.failed = false;
            }
        }
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            if property.computed && (property.method || property.kind != PropertyKind::Init)
                && property.key.as_expression().is_some_and(|key| !deferred::standalone_key(key)) { return; }
            oxc_ast_visit::walk::walk_object_property(self, property);
        }
        fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            let owner = self.collect.catalog.scopes[function.scope_id.get().unwrap().index()].function;
            let f = &self.collect.catalog.functions[owner as usize];
            if f.parent != Some(0) || self.blocked[owner as usize] { return; }
            let start = self.collect.bodies.len();
            self.collect.visit_function(function, flags);
            if self.collect.failed {
                self.collect.bodies.truncate(start);
                self.collect.failed = false;
            }
        }
    }
    let mut roots = Roots { collect: EvalBodies { scopes, catalog, bodies: Vec::new(), failed: false }, blocked: &blocked };
    roots.visit_program(program);
    (!roots.collect.bodies.is_empty()).then_some(roots.collect.bodies)
}

struct EvalBodies<'s> {
    scopes: &'s oxc_semantic::Scoping,
    catalog: &'s crate::function_catalog::FunctionCatalog,
    bodies: Vec<EvalBody>,
    failed: bool,
}
impl<'a> oxc_ast_visit::Visit<'a> for EvalBodies<'_> {
    fn visit_variable_declaration(&mut self, variables: &VariableDeclaration<'a>) {
        // Resource registration belongs to the interpreter's cleanup frame,
        // not the borrowed native helper's local resource stack.
        if matches!(variables.kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing)
            && islands::variable_island(variables) {
            self.failed = true;
            return;
        }
        if !self.failed { oxc_ast_visit::walk::walk_variable_declaration(self, variables); }
    }
    fn visit_class(&mut self, class: &Class<'a>) {
        // Initializer hooks and private names still need contextual
        // promotion descriptors. Constructors without instance elements
        // use the class's existing native setup in both tiers.
        if class.body.body.iter().any(|element| !matches!(element,
            ClassElement::MethodDefinition(method)
                if !matches!(method.key, PropertyKey::PrivateIdentifier(_)))) {
            self.failed = true;
            return;
        }
        if !self.failed { oxc_ast_visit::walk::walk_class(self, class); }
    }
    #[inline(never)]
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        if !self.failed { oxc_ast_visit::walk::walk_statement(self, statement); }
    }
    #[inline(never)]
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if !self.failed { oxc_ast_visit::walk::walk_expression(self, expression); }
    }
    #[inline(never)]
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if self.failed { return; }
        // Deferred method text includes its already-evaluated key. Keep
        // caller-context keys on the general path, as ordinary selection does.
        if property.computed && (property.method || property.kind != PropertyKind::Init)
            && property.key.as_expression().is_some_and(|key| !deferred::standalone_key(key)) {
            self.failed = true;
            return;
        }
        oxc_ast_visit::walk::walk_object_property(self, property);
    }
    #[inline(never)]
    fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        if self.failed { return; }
        let owner = self.catalog.scopes[function.scope_id.get().unwrap().index()].function;
        let constructor = match self.catalog.functions[owner as usize].kind {
            crate::function_catalog::Kind::BaseConstructor => 1, crate::function_catalog::Kind::DerivedConstructor => 2, _ => 0,
        };
        let expression = function.r#type != FunctionType::FunctionDeclaration;
        let f = &self.catalog.functions[owner as usize];
        let plan = self.catalog.module_code && constructor == 0 && !f.method
            && (expression || function.id.is_some())
            && self.catalog.functions.get(owner as usize + 1).is_none_or(|next| next.start.byte >= f.end.byte);
        let body = if plan {
            emit_function(function, expression, self.scopes, self.catalog, constructor, true)
                .or_else(|_| emit_function(function, expression, self.scopes, self.catalog, constructor, false))
        } else {
            emit_function(function, expression, self.scopes, self.catalog, constructor, false)
        };
        // Object methods are keyed by the complete property, including its
        // computed key/get/set prefix, just like the native closure plan.
        self.record(owner,
            function.r#type != FunctionType::FunctionDeclaration, body);
        if !self.failed { oxc_ast_visit::walk::walk_function(self, function, flags); }
    }
    #[inline(never)]
    fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
        if self.failed { return; }
        let owner = self.catalog.scopes[function.scope_id.get().unwrap().index()].function;
        let f = &self.catalog.functions[owner as usize];
        let plan = self.catalog.module_code
            && self.catalog.functions.get(owner as usize + 1).is_none_or(|next| next.start.byte >= f.end.byte);
        let body = if plan {
            emit_arrow(function, self.scopes, self.catalog, true)
                .or_else(|_| emit_arrow(function, self.scopes, self.catalog, false))
        } else {
            emit_arrow(function, self.scopes, self.catalog, false)
        };
        self.record(owner, true, body);
        if !self.failed { oxc_ast_visit::walk::walk_arrow_function_expression(self, function); }
    }
}
impl EvalBodies<'_> {
    fn record(&mut self, function: u32, expression: bool, body: std::result::Result<Body, &'static str>) {
        match body {
            Ok(body) if body.islands.iter().all(|site| matches!(site.1, 0 | 1 | 7 | 12 | 13 | 14))
                // A variable-declaration island receives the var scope in
                // its metadata argument. Keep the native owner if it also
                // needs the enclosing constructor target.
                && !(self.catalog.functions[function as usize].new_target && body.islands.iter().any(|site| site.1 == 12))
                && body.regexps.is_empty() && body.templates.is_empty() && body.class_sources.is_empty() => {
                self.bodies.push(EvalBody { function, expression, body });
            }
            _ => self.failed = true,
        }
    }
}

fn emit_function<'a>(f: &'a Function<'a>, expression: bool, scopes: &oxc_semantic::Scoping, fields: &islands::Captures, constructor: u8, plan: bool) -> std::result::Result<Body, &'static str> {
    emit_function_scoped(f, expression, &EmissionScopes::full(scopes, fields), fields, constructor, plan)
}
fn emit_arrow<'a>(f: &'a ArrowFunctionExpression<'a>, scopes: &oxc_semantic::Scoping, fields: &islands::Captures, plan: bool) -> std::result::Result<Body, &'static str> {
    emit_arrow_scoped(f, &EmissionScopes::full(scopes, fields), fields, plan)
}
fn emit_function_scoped<'a>(f: &'a Function<'a>, expression: bool, scopes: &EmissionScopes<'_>, fields: &islands::Captures, constructor: u8, plan: bool) -> std::result::Result<Body, &'static str> {
    let mut reason = "parameters/binding";
    emit_body_scoped(FunctionInput { statements: None,
        params: &f.params, body: f.body.as_deref(), expression: None,
        span: f.span, scope_id: f.scope_id.get(),
        private_name: if expression { f.id.as_ref().map(|id| id.name.as_str()) } else { None },
        arrow: false, suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1), constructor, completion: false, plan, script: false,
    }, scopes, fields, &mut reason).ok_or(reason)
}
fn emit_arrow_scoped<'a>(f: &'a ArrowFunctionExpression<'a>, scopes: &EmissionScopes<'_>, fields: &islands::Captures, plan: bool) -> std::result::Result<Body, &'static str> {
    let mut reason = "parameters/binding";
    let (body, expression) = match &f.body {
        ArrowFunctionBody::FunctionBody(body) => (Some(body.as_ref()), None),
        body => (None, body.as_expression()),
    };
    emit_body_scoped(FunctionInput { statements: None,
        params: &f.params, body, expression, span: f.span, scope_id: f.scope_id.get(),
        private_name: None, arrow: true, suspension: u8::from(f.r#async) << 1, constructor: 0, completion: false, plan, script: false,
    }, scopes, fields, &mut reason).ok_or(reason)
}
#[cfg(test)]
thread_local! {
    // Retain the full walk as a byte-for-byte oracle for the direct root path.
    static DIRECT_ROOT_PLAN_ORACLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn emit_body<'a>(input: FunctionInput<'a>, scopes: &oxc_semantic::Scoping, fields: &islands::Captures, reason: &mut &'static str) -> Option<Body> {
    emit_body_scoped(input, &EmissionScopes::full(scopes, fields), fields, reason)
}

fn emit_body_scoped<'a>(input: FunctionInput<'a>, scopes: &EmissionScopes<'_>, fields: &islands::Captures, reason: &mut &'static str) -> Option<Body> {
    emit_body_consuming(input, scopes, fields, reason, None, None)
}

// Whole-function analysis and hoisting run before the first callback. After a
// callback, no visitor or emitter may read that statement's descendants again.
/// Whether variable sites of the function whose scope is `scope` may cache
/// where they find their bindings: no enclosing function (or this one) has a
/// direct eval or a `with` statement, no enclosing scope is inside a `with`,
/// and the code is not eval code, whose enclosing environments vary by call.
/// Then no environment between a site and its binding gains or loses a name
/// after it is created, so the binding is always the same number of Scopes
/// up, at the same slot. `OFFSCRIPT_TIER0_CACHED_NAMES=0` turns it off.
fn cached_names(fields: &islands::Captures, scope: Option<oxc_syntax::scope::ScopeId>) -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_TIER0_CACHED_NAMES").is_none_or(|value| value != "0")) {
        return false;
    }
    // Module code is strict and has no `with`; an import binding's boxed
    // metadata keeps its cached sites on the runtime's import path.
    if fields.eval_code { return false; }
    let Some(mut current) = scope.map(|id| id.index() as u32) else { return false };
    loop {
        let Some(fact) = fields.scopes.get(current as usize) else { return false };
        let Some(function) = fields.functions.get(fact.function as usize) else { return false };
        if fact.in_with || function.direct_eval || function.with { return false; }
        match fact.parent { Some(parent) => current = parent, None => return true }
    }
}
fn emit_body_consuming<'a>(input: FunctionInput<'a>, scopes: &EmissionScopes<'_>, fields: &islands::Captures, reason: &mut &'static str,
    mut consumed: Option<&mut dyn FnMut(Option<&Statement<'a>>, &Body)>,
    stable_source: Option<&'a str>,
) -> Option<Body> {
    let FunctionInput { statements, params, body, expression, span, scope_id, private_name, arrow, suspension, constructor, completion, plan, script } = input;
    let statements = statements.or_else(|| body.map(|body| body.statements.as_slice()));
    // Three slots suffice for lexical this/new.target. Only an arrow that
    // calls super() must retain the running constructor, entry receiver and
    // metadata as well. Decide once, before any arrow can share the cell.
    struct ArrowSuper { arrow: bool, found: bool }
    impl<'a> oxc_ast_visit::Visit<'a> for ArrowSuper {
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_class(&mut self, _: &Class<'a>) {}
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            let outer = std::mem::replace(&mut self.arrow, true);
            oxc_ast_visit::walk::walk_arrow_function_expression(self, f);
            self.arrow = outer;
        }
        fn visit_call_expression(&mut self, c: &CallExpression<'a>) {
            self.found |= self.arrow && matches!(c.callee, Expression::Super(_));
            oxc_ast_visit::walk::walk_call_expression(self, c);
        }
    }
    let derived_super_cell = if constructor == 2 {
        use oxc_ast_visit::Visit;
        let mut scan = ArrowSuper { arrow: false, found: false };
        scan.visit_formal_parameters(params);
        if let Some(statements) = statements { for statement in statements { scan.visit_statement(statement); }; }
        scan.found
    } else { false };
    struct DynamicBindings(bool);
    impl<'a> oxc_ast_visit::Visit<'a> for DynamicBindings {
        fn visit_statement(&mut self, statement: &Statement<'a>) {
            if !self.0 { oxc_ast_visit::walk::walk_statement(self, statement); }
        }
        fn visit_expression(&mut self, expression: &Expression<'a>) {
            if !self.0 { oxc_ast_visit::walk::walk_expression(self, expression); }
        }
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let mut callee = &call.callee;
            while let Expression::ParenthesizedExpression(p) = callee { callee = &p.expression; }
            self.0 |= !call.optional && matches!(callee, Expression::Identifier(id) if id.name == "eval");
            if !self.0 { oxc_ast_visit::walk::walk_call_expression(self, call); }
        }
    }
    use oxc_ast_visit::Visit as _;
    let scope_fact = scope_id.and_then(|id| fields.scopes.get(id.index()));
    let inherited_with = scope_fact.is_some_and(|scope| scope.in_with);
    let with_bindings = inherited_with || scope_fact.is_some_and(|scope| fields.functions[scope.function as usize].with);
    let mut dynamic = DynamicBindings(with_bindings);
    // The catalog already propagates eval/with through ancestor scopes. A
    // non-dynamic scope proves this complete subtree has no direct eval.
    // `with`, synthetic inputs, and expression-only eval retain the exact scan.
    if scope_id.and_then(|id| fields.scopes.get(id.index())).is_none_or(|scope| scope.dynamic) {
        dynamic.visit_formal_parameters(params);
        if let Some(statements) = statements { for statement in statements { dynamic.visit_statement(statement); } }
        if let Some(expression) = expression { dynamic.visit_expression(expression); }
    }

    let non_simple = params.rest.is_some() || params.items.iter().any(|p| p.initializer.is_some() || !matches!(p.pattern, BindingPattern::BindingIdentifier(_)));

    // Closures and observed arguments need shared Scope storage. Leaf
    // functions retain registers unless their binding count exceeds 512.
    use oxc_ast_visit::Visit;
    struct Arguments<'s> {
        scopes: &'s EmissionScopes<'s>,
        root: Option<oxc_syntax::scope::ScopeId>,
        arrows: usize,
        observed: bool,
        captured: bool,
    }
    impl<'a> Visit<'a> for Arguments<'_> {
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            self.arrows += 1;
            oxc_ast_visit::walk::walk_arrow_function_expression(self, f);
            self.arrows -= 1;
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if id.name != "arguments" { return; }
            // An arrow's explicit arguments parameter/local shadows the
            // enclosing implicit arguments binding, without capturing it.
            if let (Some(root), Some(reference)) = (self.root, id.reference_id.get()) {
                if let Some(symbol) = self.scopes.get_reference(reference).symbol_id() {
                    let scope = self.scopes.symbol_scope_id(symbol);
                    if scope != root && self.scopes.scope_ancestors(scope).any(|id| id == root) { return; }
                }
            }
            self.observed = true;
            self.captured |= self.arrows != 0;
        }
    }
    let mut arguments = Arguments { scopes, root: scope_id, arrows: 0, observed: false, captured: false };
    // The catalog includes implicit arguments references propagated through
    // arrows. An unused implicit binding proves this scan would find nothing.
    // Explicitly shadowed/synthetic bindings keep the precise scope walk.
    let unused_arguments = !arrow && scope_id.and_then(|id| {
        let scope = fields.scopes.get(id.index())?;
        fields.functions.get(scope.function as usize).filter(|function| function.scope as usize == id.index()
            && function.start.byte == span.start && function.end.byte == span.end)
    }).is_some_and(|function| function.simple_parameters && function.implicit_arguments && !function.needs_arguments);
    #[cfg(test)]
    if unused_arguments {
        arguments.visit_formal_parameters(params);
        if let Some(statements) = statements { for statement in statements { arguments.visit_statement(statement); } }
        if let Some(expression) = expression { arguments.visit_expression(expression); }
        assert!(!arguments.observed && !arguments.captured, "unused arguments catalog proof");
    }
    // Arrows (including script roots) never own arguments. Every consumer
    // of these facts is guarded by !arrow, so their scan would be unused.
    let parameter_arguments = if !arrow && !unused_arguments {
        arguments.visit_formal_parameters(params);
        let parameter_arguments = arguments.observed;
        if let Some(statements) = statements { for statement in statements { arguments.visit_statement(statement); }; }
        if let Some(expression) = expression { arguments.visit_expression(expression); }
        parameter_arguments
    } else { false };
    // Collect layout/creation facts during the existing island walk. Facts
    // stop at maximal islands; their execution-context keys still get sites.
    let mut island_plan = islands::Plan::new();
    island_plan.direct = fields.direct;
    // Direct roots own their global environment unconditionally; setup extracts
    // their root bindings and clears release flags. Without classes, expression
    // islands have direct emitters; layout facts and native ordinals are unused.
    let direct_root = script && fields.direct && fields.classes.is_empty()
        && params.items.is_empty() && params.rest.is_none();
    #[cfg(test)]
    let direct_root = direct_root && !DIRECT_ROOT_PLAN_ORACLE.with(|force| force.get());
    if !direct_root { island_plan.visit_formal_parameters(params); }
    let parameter_closures = island_plan.closures;
    if !direct_root {
        if let Some(statements) = statements { for statement in statements { island_plan.visit_statement(statement); }; }
        if let Some(expression) = expression { island_plan.visit_expression(expression); }
    }
    #[cfg(test)] {
        struct Creations { closures: bool, lexical: bool, patterns: bool, declarations: bool }
        impl<'a> Visit<'a> for Creations {
            fn visit_statement(&mut self, s: &Statement<'a>) {
                if islands::statement_kind(s).is_some() && islands::safe_statement(s) { self.closures = true; }
                else { oxc_ast_visit::walk::walk_statement(self, s); }
            }
            fn visit_expression(&mut self, e: &Expression<'a>) {
                if let Some(kind) = islands::expression_kind(e).filter(|&kind| kind != 14) { self.closures |= kind != 0; }
                else { oxc_ast_visit::walk::walk_expression(self, e); }
            }
            fn visit_class(&mut self, _: &Class<'a>) { self.closures = true; }
            fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) { self.closures = true; }
            fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) { self.closures = true; }
            fn visit_catch_clause(&mut self, c: &CatchClause<'a>) {
                self.lexical |= c.param.is_some();
                oxc_ast_visit::walk::walk_catch_clause(self, c);
            }
            fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
                self.declarations = true;
                if islands::variable_island(v) { self.closures = true; return; }
                self.patterns |= v.declarations.iter().any(|d| !matches!(d.id, BindingPattern::BindingIdentifier(_)));
                self.lexical |= v.kind != VariableDeclarationKind::Var;
                oxc_ast_visit::walk::walk_variable_declaration(self, v);
            }
        }
        let mut creations = Creations { closures: false, lexical: false, patterns: false, declarations: false };
        if let Some(statements) = statements { for statement in statements { creations.visit_statement(statement); } }

        if let Some(expression) = expression { creations.visit_expression(expression); }
        // Parameter-created closures must see only the parameter environment.
        // Until a separate var environment is emitted, conservatively retain
        // native execution for defaults containing closures and body vars.
        let mut parameter_creations = Creations { closures: false, lexical: false, patterns: false, declarations: false };
        parameter_creations.visit_formal_parameters(params);
        assert_eq!(parameter_closures, parameter_creations.closures);
        creations.closures |= parameter_closures;

        if !direct_root {
            assert_eq!(island_plan.closures, creations.closures);
            assert_eq!(island_plan.lexical, creations.lexical);
            assert_eq!(island_plan.patterns, creations.patterns);
            assert_eq!(island_plan.declarations, creations.declarations);
        }
    }
    // Regexp creation reads no borrowed bindings. Keep a leaf's register
    // locals and avoid allocating a Scope just to create the literal.
    let has_islands = island_plan.sites.values().any(|&(kind, _, _)| !matches!(kind, 0 | 14));
    // Regexp/template site helpers borrow no constructor state. Other
    // contextual expression islands retain the complete native fallback.

    if plan && (non_simple || dynamic.0 || !island_plan.sites.is_empty() || island_plan.patterns || constructor != 0) { return None; }
    let duplicate_parameters = if non_simple { false }
    else if params.items.len() <= 32 {
        params.items.iter().enumerate().any(|(index, p)| {
            let BindingPattern::BindingIdentifier(id) = &p.pattern else { return false; };
            params.items[..index].iter().any(|p| matches!(&p.pattern,
                BindingPattern::BindingIdentifier(previous) if previous.symbol_id.get() == id.symbol_id.get()))
        })
    } else {
        let mut seen = FastSet::with_capacity(params.items.len());
        params.items.iter().any(|p| match &p.pattern {
            BindingPattern::BindingIdentifier(id) => !seen.insert(id.symbol_id.get()),
            _ => false,
        })
    };
    let exact_initializer = fields.field_initializers.contains_key(&(span.start, span.end));
    let mut eval_owner = scope_id.filter(|_| dynamic.0 && arrow).and_then(|id| fields.scopes.get(id.index()))
        .and_then(|scope| fields.functions.get(scope.function as usize));
    while eval_owner.is_some_and(|f| f.kind == crate::function_catalog::Kind::Arrow) {
        eval_owner = eval_owner.and_then(|f| f.parent).and_then(|id| fields.functions.get(id as usize));
    }
    let initializer = exact_initializer || arrow && dynamic.0 && fields.field_initializers.keys().any(|&(start, end)| {
        start <= span.start && span.end <= end
            && eval_owner.is_none_or(|owner| owner.start.byte < start || owner.end.byte > end)
    });
    let actual_body = if arguments.observed && !arrow && !script && !initializer && constructor == 0
        && !dynamic.0 && !with_bindings && suspension == 0 && !non_simple && !duplicate_parameters
        && params.items.iter().all(|p| matches!(&p.pattern, BindingPattern::BindingIdentifier(id) if id.name != "arguments")) {
        statements
    } else { None };
    let unmapped = params.items.is_empty() || scope_id.is_some_and(|id| scopes.scope_flags(id).is_strict_mode());
    let returned_actual = actual_body.and_then(jawsm::oxc::returned_actual);
    let forwarded_actual = actual_body.filter(|_| params.items.is_empty()).and_then(jawsm::oxc::returned_actual_call);
    let local_actuals = returned_actual.is_none() && forwarded_actual.is_none() && actual_body.is_some_and(|body| jawsm::oxc::local_actuals(body, (!unmapped).then_some(params)));
    if local_actuals || returned_actual.is_some() || forwarded_actual.is_some() { arguments.observed = false; }
    let eval_function = !script && (initializer || eval_owner.map_or(!arrow, |f| f.kind != crate::function_catalog::Kind::Script))
        || fields.enclosing.new_target;
    let eval_derived = constructor == 2 || arrow && eval_owner.is_some_and(|f| f.kind == crate::function_catalog::Kind::DerivedConstructor);
    let site_anchor = scope_id.and_then(|id| fields.scopes.get(id.index()))
        .and_then(|scope| fields.functions.get(scope.function as usize))
        .map(|function| match (function.kind, function.class) {
            (crate::function_catalog::Kind::BaseConstructor | crate::function_catalog::Kind::DerivedConstructor, Some(class)) =>
                fields.classes.get(class as usize).map_or(function.start.byte, |class| class.start),
            _ => function.start.byte,
        });
    // With no observers of the parameter environment, literal initializers
    // can fill the ordinary parameter registers. Restrict the body to one
    // expression so there are no body declarations that copy a parameter.
    let simple_leaf = non_simple && !plan && !script && !dynamic.0 && !with_bindings
        && !arguments.observed && !parameter_closures && !island_plan.closures
        && !has_islands && !island_plan.lexical && !initializer && constructor == 0 && suspension == 0
        && scope_id.is_some_and(|id| scopes.binding_count(id) <= 512)
        && (expression.is_some() || matches!(statements, Some([Statement::ReturnStatement(_)])));
    let rest_length = statements.filter(|_| simple_leaf)
        .and_then(|body| jawsm::oxc::returned_rest_length(params, body));
    let register_defaults = simple_leaf && params.rest.is_none() && params.items.iter().all(|p| {
        matches!(p.pattern, BindingPattern::BindingIdentifier(_))
            && p.initializer.as_deref().is_none_or(|e| matches!(e.get_inner_expression(),
                Expression::NumericLiteral(_) | Expression::BooleanLiteral(_) | Expression::NullLiteral(_) | Expression::StringLiteral(_)))
    });
    let non_simple = non_simple && rest_length.is_none() && !register_defaults;
    let returned_actual = returned_actual.or_else(|| rest_length.map(|n| !n));
    let needs_scope = script || dynamic.0 || non_simple || has_islands || island_plan.closures
        || (!arrow && arguments.observed) || scope_id.is_some_and(|id| scopes.binding_count(id) > 512);
    // A lexical declaration alone need not materialize an environment.
    // Ordinary leaf calls can use the existing TDZ-checked frame window.
    // Linked callable bodies with islands keep their block bindings in the
    // heap. Keep an owning Scope as well, so reads of those bindings do not
    // treat the placeholder in `bindings` as an argument register.
    let register_lexicals = !needs_scope && (fields.direct || island_plan.sites.is_empty())
        && island_plan.lexical && !plan && !initializer
        && suspension == 0 && constructor == 0 && !with_bindings && !duplicate_parameters
        && !island_plan.patterns && block_slots::enabled()
        && scope_id.is_some_and(|id| scopes.binding_count(id) <= 64)
        && statements.is_some_and(|body| {
            let mut has_lexical = false;
            for statement in body {
                match statement {
                    Statement::ClassDeclaration(_) => return false,
                    Statement::VariableDeclaration(v) if v.kind != VariableDeclarationKind::Var => {
                        if !matches!(v.kind, VariableDeclarationKind::Let | VariableDeclarationKind::Const)
                            || v.declarations.iter().any(|d| !matches!(d.id, BindingPattern::BindingIdentifier(_))) {
                            return false;
                        }
                        has_lexical = true;
                    }
                    _ => {}
                }
            }
            has_lexical
        });
    let keep_receiver = island_plan.receiver_reads >= 3 && !arrow && constructor == 0
        && suspension == 0 && !script && !plan && !with_bindings && !non_simple;
    let mut emitter = Emitter {
        frame_bindings: FastMap::default(),
        body: Body {
            register_inputs: RegisterInputs(if !script && !non_simple && !dynamic.0 && !with_bindings { 2 } else { 0 }),
            deferred: None,
            flat_plan: false,
            slot_sites: Vec::new(),
            capture_sites: Vec::new(),
            deferred_creators: false,
            source_end: span.end,
            regexps: Vec::new(),
            templates: Vec::new(),
            call_sites: Vec::new(),
            call_anchor: None,
            class_sources: Vec::new(),
            // Detached native bodies currently lack the enclosing object-
            // environment and field-eval early-error witnesses. Keep those
            // closures interpreted until native promotion carries the context.
            no_tierup: inherited_with || initializer && arrow && dynamic.0,
            code: {
                let mut code = Vec::with_capacity(36 + if plan { 0 } else { (span.size() as usize).min(4096) });
                code.resize(36, 0);
                code[32..36].fill(255);
                code
            },
            context_ops: Vec::new(),
            private_fixups: Vec::new(),
            creations: Vec::new(),
            layouts: Vec::new(),
            layout_fixups: Vec::new(),
            islands: Vec::new(),
            names: body_names::Names::default(),
            fixups: Vec::new(),
            scope_keys: Vec::new(),
            binding_flags: Vec::new(),
            release: Vec::new(),
            release_arguments: false,
            dynamic_bindings: dynamic.0,
            own_scope: needs_scope || (island_plan.lexical && !register_lexicals),
            arguments: !initializer && !arrow && (arguments.observed || dynamic.0),
            arrow,
            non_simple,
            suspension,
            constructor,
            derived_super_cell: derived_super_cell || (constructor == 2 && has_islands),
            strings: Vec::new(),
            string_fixups: Vec::new(),
            jumps: Vec::new(),
            registers: 0,
            parameters: 0,
        },
        bindings: FastMap::new(),
        scope_bindings: Vec::new(),
        scopes,
        enumerated_key: None,
        receiver_register: None,
        field_captures: fields,
        branches: Vec::new(),
        cleanups: Vec::new(),
        catch_names: Vec::new(),
        declarations: FastSet::new(),
        environments: Vec::new(),
        body_declarations: island_plan.declarations,
        island_sites: island_plan.sites,
        name_indices: stable_source.map_or_else(name_indices::NameIndices::default, name_indices::NameIndices::stable),
        next: 0,
        strict: scope_id.is_some_and(|id| scopes.scope_flags(id).is_strict_mode()),
        failure: None,
        last_call: None,
        last_eval: None,
        dynamic_bindings: dynamic.0,
        completion_register: None,
        actual_register: None,
        eval_flags: u16::from(scope_id.is_some_and(|id| scopes.scope_flags(id).is_strict_mode()))
            // Arrows have their own variable environment, independently of
            // the inherited this/new.target environment.
            | if !script { 2 } else { 0 }
            | if eval_function { 32 } else { 0 }
            | if eval_derived { 8 } else { 0 }
            | if initializer { 16 | 32 } else { 0 }
            | if with_bindings { 256 } else { 0 },
        in_parameters: non_simple,
        with_bindings,
        function_scope_id: scope_id,
        site_anchor,
        private_name,
        cached: !with_bindings && !dynamic.0 && cached_names(fields, scope_id),
        static_own: false,
        scope_probe: scope_stats::enabled().then(|| scope_stats::Probe::scan(Some(params), statements.unwrap_or(&[]), expression, scopes)),
    };
    emitter.static_own = emitter.cached && !script && !non_simple && static_slots();
    if script {
        let slot = emitter.temp()?;
        emitter.completion_register = Some(slot);
        if fields.direct && fields.eval_code && emitter.eval_flags & 1 == 0 {
            // The lexical environment (possibly a fresh let scope) and
            // the var environment inherited by nested eval are distinct.
            emitter.op(Op::EvalVarScope);
        }
        // In eval a directive is also an expression statement, and its
        // completion survives subsequent empty statements or declarations.
        if let Some(directive) = body.filter(|_| fields.eval_code).and_then(|body| body.directives.last()) {
            emitter.string(directive.expression.value.encode_utf16().collect());
        } else {
            emitter.op(Op::Undefined);
        }
        emitter.reg_op(Op::Store, slot);
    }
    for (index, param) in params.items.iter().enumerate() {
        for id in pattern_names(&param.pattern) {
            if id.name == "arguments" { emitter.body.arguments = false; }
            let existing = emitter.bindings.contains_key(&id.symbol_id.get()?);
            if emitter.binding(id).is_none() { *reason = "special parameter binding"; return None; }
            if emitter.body.own_scope {
                let slot = if existing { emitter.scope_bindings.iter().position(|&symbol| symbol == id.symbol_id.get().unwrap())? } else { emitter.scope_bindings.len() - 1 };
                // The last occurrence initializes a duplicate binding and is
                // the only parameter position mapped by sloppy arguments.
                emitter.body.binding_flags[slot] = 8 | u32::try_from(index).ok()?.checked_mul(512)?;
            } else if duplicate_parameters {
                // Scope-free duplicates still use registers. Initialize each
                // position explicitly so missing final arguments overwrite
                // earlier values without allocating an environment.
                emitter.op(Op::Argument); emitter.body.code.extend((index as u32).to_le_bytes());
                emitter.reg_op(Op::Store, emitter.bindings[&id.symbol_id.get()?]);
            }
        }
        if !non_simple { emitter.body.parameters += 1; }
    }
    if let Some(rest) = &params.rest && rest_length.is_none() {
        for id in pattern_names(&rest.rest.argument) {
            if id.name == "arguments" { emitter.body.arguments = false; }
            emitter.binding(id)?;
            *emitter.body.binding_flags.last_mut()? = 8;
        }
    }
    if duplicate_parameters && !emitter.body.own_scope { emitter.body.parameters = 0; }
    if local_actuals {
        let slot = emitter.temp()?;
        emitter.actual_register = Some(slot);
        emitter.op(Op::Undefined);
        emitter.reg_op(Op::Store, slot);
    }
    // Repeated property reads of the same method receiver use LoadForGet.
    // Reserve the slot after the parameters, before expression temporaries.
    if keep_receiver {
        let receiver = emitter.temp()?;
        emitter.op(Op::This);
        emitter.reg_op(Op::Store, receiver);
        emitter.receiver_register = Some(receiver);
    }
    let parameter_bindings = emitter.body.scope_keys.len();
    // Emit parameter initialization before hoisting body identifiers. Reads
    // resolved by oxc to an outer binding must not see a body var environment.
    // The conservative overlap guard below protects the shared-scope subset.
    let parameter_start = emitter.body.code.len();
    if register_defaults {
        for param in &params.items {
            if let Some(initializer) = &param.initializer {
                let BindingPattern::BindingIdentifier(id) = &param.pattern else { return None };
                let register = emitter.bindings[&id.symbol_id.get()?];
                emitter.reg_op(Op::Load, register);
                let done = emitter.jump(Op::JumpDefined);
                emitter.expr(initializer)?;
                emitter.reg_op(Op::Store, register);
                emitter.patch(done, emitter.body.code.len());
            }
        }
    } else if non_simple {
        for (index, param) in params.items.iter().enumerate() {
            emitter.op(Op::Argument); emitter.body.code.extend((index as u32).to_le_bytes());
            let mut prepared = emitter.prepare_target(Target::Binding(&param.pattern, 8))?;
            if let Some(initializer) = param.initializer.as_deref() {
                let name = match &param.pattern { BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()), _ => None };
                prepared.default = Some((initializer, name));
            }
            if emitter.apply_target(prepared).is_none() { *reason = emitter.failure.unwrap_or("parameter initializer"); return None; }
        }
        if let Some(rest) = &params.rest {
            emitter.op(Op::RestArguments); emitter.body.code.extend((params.items.len() as u32).to_le_bytes());
            if emitter.target(Target::Binding(&rest.rest.argument, 8)).is_none() { *reason = emitter.failure.unwrap_or("rest parameter"); return None; }
        }
    }
    emitter.in_parameters = false;
    let parameter_reads: FastSet<_> = emitter.body.fixups.iter().filter_map(|&offset| {
        let (at, key) = Body::operand(&emitter.body.code, offset);
        (at > parameter_start).then_some(key as u32)
    }).collect();
    if let Some(statements) = statements {
        for statement in statements {
            if let Some(f) = statement_function(statement) {
                if f.id.as_ref()?.name == "arguments" { emitter.body.arguments &= parameter_arguments; }
                emitter.binding(f.id.as_ref()?)?;
                emitter.declarations.insert(f.span.end);
            }
        }
    }
    // Hoist all vars before resolving any identifier, including reads before
    // initialization; scope/layout metadata comes directly from oxc.
    struct Hoist<'e, 'a, 's> {
        emitter: &'e mut Emitter<'a, 's>,
        failed: bool,
        vars: Vec<(u32, oxc_syntax::symbol::SymbolId)>,
        track_vars: bool,
    }
    impl<'a> Visit<'a> for Hoist<'_, 'a, '_> {
        // Expressions cannot introduce vars in this function. Function/class
        // expressions own their declarations; eval is handled dynamically.
        fn visit_expression(&mut self, _: &Expression<'a>) {}
        fn visit_class(&mut self, _: &Class<'a>) {}
        fn visit_function(&mut self, function: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
            if function.r#type == FunctionType::FunctionDeclaration {
                if let Some(symbol) = self.emitter.annex_binding(function) {
                    self.failed |= self.emitter.bind_name(function.id.as_ref().unwrap().name.as_str(), symbol).is_none();
                }
            }
        }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
            if v.kind != VariableDeclarationKind::Var { return; }
            for d in &v.declarations {
                for id in pattern_names(&d.id) {
                    self.failed |= self.emitter.binding(id).is_none();
                    if self.track_vars {
                        if let Some(symbol) = id.symbol_id.get() { self.vars.push((self.emitter.name_indices.get(id.name.as_str(), &self.emitter.body.names).unwrap(), symbol)); }
                    }
                }
            }
        }
    }
    let mut hoist = Hoist {
        emitter: &mut emitter,
        failed: false,
        vars: Vec::new(),
        track_vars: non_simple && (parameter_closures || !parameter_reads.is_empty()),
    };
    if let Some(statements) = statements { for statement in statements { hoist.visit_statement(statement); }; }
    if hoist.failed {
        *reason = emitter.failure.unwrap_or("lexical/destructured binding");
        return None;
    }
    let vars = std::mem::take(&mut hoist.vars);
    drop(hoist);
    if let Some(statements) = statements {
        // Reserve all body slots before any initializer can read a later one.
        let first_lexical = emitter.next;
        for statement in statements {
            if let Statement::ClassDeclaration(c) = statement {
                emitter.binding(c.id.as_ref()?)?;
                *emitter.body.binding_flags.last_mut()? = 2;
            }
            if let Statement::VariableDeclaration(v) = statement {
                let flags = match v.kind { VariableDeclarationKind::Let => 2, VariableDeclarationKind::Const | VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => 1, VariableDeclarationKind::Var => continue };
                for d in &v.declarations {
                    for id in pattern_names(&d.id) {
                        if register_lexicals {
                            let register = emitter.temp()?;
                            let key = emitter.name_index(id.name.as_str());
                            emitter.frame_bindings.insert(id.symbol_id.get()?, block_slots::FrameBinding {
                                register, key, constant: flags == 1,
                            });
                            continue;
                        }
                        let previous = emitter.body.scope_keys.len();
                        // Parameter expressions still own an implicit arguments binding;
                        // the overlapping body lexical gets its child environment below.
                        if id.name == "arguments" && !non_simple { emitter.body.arguments = false; }
                        emitter.binding(id)?;
                        if emitter.body.scope_keys.len() == previous { return None; }
                        *emitter.body.binding_flags.last_mut()? = flags;
                    }
                }
            }
        }
        if register_lexicals {
            emitter.frame_range(Op::EnterFrame, first_lexical, emitter.next - first_lexical);
        }
        // EvalDeclarationInstantiation must walk body lexicals before reaching
        // the variable environment. Compact its root slots in place; only the
        // dynamic subset needs a separate lexical layout.
        let mut eval_lexicals = LexicalLayout { bindings: Vec::new(), captured: true, stats: 0, frame: None };
        if dynamic.0 && !script {
            let mut write = parameter_bindings;
            for read in parameter_bindings..emitter.body.scope_keys.len() {
                let key = emitter.body.scope_keys[read];
                let flags = emitter.body.binding_flags[read];
                if flags & 3 != 0 {
                    eval_lexicals.bindings.push(LexicalBinding { key, flags, release: false, symbol: u32::MAX });
                } else {
                    emitter.body.scope_keys[write] = key;
                    emitter.body.binding_flags[write] = flags;
                    emitter.scope_bindings[write] = emitter.scope_bindings[read];
                    write += 1;
                }
            }
            emitter.body.scope_keys.truncate(write);
            emitter.body.binding_flags.truncate(write);
            emitter.scope_bindings.truncate(write);
        }
        if non_simple && (dynamic.0 || emitter.body.scope_keys[parameter_bindings..].iter().any(|key| parameter_reads.contains(key))
            || (parameter_closures && (emitter.body.scope_keys.len() > parameter_bindings || emitter.body_declarations
                || statements.iter().any(|s| statement_function(s).is_some())))) {
            // Parameter-created closures capture this environment before body
            // vars exist. Body vars/lexicals get a child environment; a var
            // redeclaring a parameter copies its initialized value once.
            let parameters: FastSet<_> = emitter.body.scope_keys[..parameter_bindings].iter().copied().collect();
            // The implicit arguments binding is a parameter-environment cell
            // too, although it has no explicit parameter symbol/slot here.
            let implicit_arguments = if emitter.body.arguments { emitter.name_indices.get("arguments", &emitter.body.names) } else { None };
            let mut layout = LexicalLayout { bindings: Vec::new(), captured: false, stats: 2, frame: None };
            let mut keys = FastSet::new();
            for (slot, &key) in emitter.body.scope_keys.iter().enumerate().skip(parameter_bindings) {
                keys.insert(key);
                let captured = emitter.captured(emitter.scope_bindings[slot]);
                layout.captured |= captured;
                let flags = emitter.body.binding_flags[slot];
                layout.bindings.push(LexicalBinding { key, flags: flags | if flags & 3 == 0 && (parameters.contains(&key) || Some(key) == implicit_arguments) { 256 } else { 0 }, release: !captured, symbol: u32::MAX });
            }
            let mut vars = vars;
            for statement in statements {
                if let Some(f) = statement_function(statement) {
                    let id = f.id.as_ref()?;
                    vars.push((emitter.name_indices.get(id.name.as_str(), &emitter.body.names).unwrap(), id.symbol_id.get()?));
                }
            }
            for (key, symbol) in vars {
                if keys.insert(key) {
                    let captured = emitter.captured(symbol);
                    layout.captured |= captured;
                    layout.bindings.push(LexicalBinding { key, flags: 4 | if parameters.contains(&key) || Some(key) == implicit_arguments { 256 } else { 0 }, release: !captured, symbol: u32::MAX });
                }
            }
            emitter.body.scope_keys.truncate(parameter_bindings);
            emitter.body.binding_flags.truncate(parameter_bindings);
            emitter.scope_bindings.truncate(parameter_bindings);
            let at = emitter.body.code.len();
            if emitter.enter_layout(layout)? { emitter.body.code[at] = Op::ParameterBodyScope.primary(); }
        }
        if !eval_lexicals.bindings.is_empty() { emitter.enter_layout(eval_lexicals)?; }
        if !plan {
            for statement in statements {
                if let Some(f) = statement_function(statement) {
                    let name = f.id.as_ref()?.name.as_str();
                    if !fields.direct && (f.generator || f.r#async) { emitter.island(f.span.start)?; }
                    else {
                        emitter.closure(f.span);
                        // Direct creation records/recipes already set the
                        // declaration's name before publishing the closure.
                        if !fields.direct { emitter.function_name(name); }
                        emitter.name(Op::WriteVar, name);
                    }
                }
            }
            if suspension & 1 != 0 { emitter.op(Op::GeneratorStart); }
            let resources = emitter.begin_resources(statements.iter().filter_map(resources::declaration))?;
            if let Some(consumed) = consumed.as_mut() { consumed(None, &emitter.body); }
            // A run of field stores (field_run_begin); not in streamed bodies,
            // whose bytes leave before the run's jump is known.
            // Only in functions that can be constructors: ordinary functions
            // and base class constructors, not methods or accessors.
            let constructible = scope_id.and_then(|id| fields.scopes.get(id.index()))
                .and_then(|scope| fields.functions.get(scope.function as usize))
                .is_some_and(|function| matches!(function.kind, crate::function_catalog::Kind::Function | crate::function_catalog::Kind::BaseConstructor | crate::function_catalog::Kind::DerivedConstructor));
            let (run_start, run_length) = if constructible && consumed.is_none() && !script && !arrow && suspension == 0 && !completion {
                jawsm::oxc::field_run(statements, params)
            } else { (0, 0) };
            let projected = if !script && suspension == 0 && !completion && consumed.is_none()
                && let Some(view) = jawsm::intrinsics::own_queries::projection(statements) {
                emitter.own_projection(view)?;
                true
            } else { false };
            let mut run = None;
            for (index, statement) in statements.iter().enumerate() {
                if projected { break; }
                if run_length > 0 && index == run_start {
                    run = emitter.field_run_begin(&statements[run_start..run_start + run_length]);
                    if run.is_none() {
                        *reason = emitter.failure.unwrap_or("field run");
                        return None;
                    }
                }
                if let Some(property) = returned_actual {
                    emitter.op(Op::ActualProperty);
                    emitter.body.code.extend(property.to_le_bytes());
                    emitter.op(Op::Return);
                } else if let Some(call) = forwarded_actual {
                    emitter.return_forwarded_actual(call)?;
                } else if emitter.statement(statement).is_none() {
                    *reason = emitter.failure.unwrap_or("parameters/binding");
                    return None;
                }
                if let Some(consumed) = consumed.as_mut() {
                    debug_assert!(emitter.branches.is_empty() && emitter.catch_names.is_empty());
                    // Resource cleanup can span statements, but its retained
                    // entries contain registers, never AST pointers.
                    debug_assert!(emitter.cleanups.iter().all(|c| !matches!(c.kind, CleanupKind::Finally(_))));
                    consumed(Some(statement), &emitter.body);
                }
                if run_length > 0 && index + 1 == run_start + run_length {
                    if let Some(run) = run.take() { emitter.field_run_end(run, &statements[run_start..run_start + run_length]); }
                }
            }
            emitter.end_resources(resources)?;
        }
    }
    if let Some(expression) = expression.filter(|_| !plan) {
        let emitted = if fields.initializer_names.contains(&span.start) {
            emitter.named_initializer(expression).map(|()| emitter.op(Op::Return))
        } else if completion {
            // Eval returns a completion without a function identity. It must
            // not tail-transfer through the lazy-function entry protocol.
            emitter.expr(expression).map(|()| emitter.op(Op::Return))
        } else { emitter.returned(expression) };
        if emitted.is_none() {
            *reason = emitter.failure.unwrap_or("parameters/binding");
            return None;
        }
    }
    if plan {
        // Creation sites and the immutable root Scope layout suffice for
        // native children and promotion. Expressions remain unlowered.
        struct Children<'e> { creations: &'e mut Vec<Creation> }
        impl<'a> Visit<'a> for Children<'_> {
            fn visit_function(&mut self, f: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
                self.creations.push(Creation { at: 0, start: f.span.start, end: f.span.end, environments: Vec::new() });
            }
            fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
                self.creations.push(Creation { at: 0, start: f.span.start, end: f.span.end, environments: Vec::new() });
            }
        }
        // Table: count, then (distance from parent end, opcode, operand).
        // Normal creator/recipe placement patches the last two cells.
        // This setup metadata is never an executable function body.
        let mut children = Children { creations: &mut emitter.body.creations };
        if let Some(body) = body { children.visit_function_body(body); }
        if let Some(expression) = expression { children.visit_expression(expression); }
        let count = emitter.body.creations.len() as u32;
        emitter.body.code.extend(count.to_le_bytes());
        for creation in &mut emitter.body.creations {
            emitter.body.code.extend((span.end - creation.end).to_le_bytes());
            emitter.body.code.push(Op::Closure.primary());
            creation.at = emitter.body.code.len();
            emitter.body.code.extend(0u32.to_le_bytes());
        }
    }
    if !plan {
        if let Some(slot) = emitter.completion_register { emitter.reg_op(Op::Load, slot); }
        else { emitter.op(Op::Undefined); }
        emitter.op(Op::Return);
    } else {
        emitter.body.deferred = Some(span.size() as usize);
    }
    
    if emitter.body.arguments {
        let explicit = emitter.body.scope_keys.iter().position(|&key| &emitter.body.names[key as usize] == "arguments");
        // A body lexical left in this environment suppresses the implicit
        // binding, including with rest parameters and no parameter read.
        if explicit.is_some_and(|slot| emitter.body.binding_flags[slot] & 3 != 0) {
            emitter.body.arguments = false;
        }
        // Only an appended implicit binding occupies the cleanup slot after
        // the explicit keys. Body lexicals may have moved to a child scope.
        emitter.body.release_arguments = emitter.body.arguments && !dynamic.0 && !arguments.captured && explicit.is_none();
    }
    if emitter.body.own_scope && (island_plan.closures || emitter.body.arguments) {
        emitter.body.release = emitter.scope_bindings.iter().enumerate().map(|(slot, &symbol)| {
            // Mapped arguments can escape even without an explicit closure.
            // Their parameter aliases keep the same cells after this return.
            if emitter.body.arguments && slot < parameter_bindings { return false; }
            if scope_id.is_none() { return false; }
            !dynamic.0 && !scopes.captured(symbol)
        }).collect();
    }
    if emitter.body.layouts.iter().any(|layout| layout.frame.is_none()) {
        emitter.body.registers = emitter.body.registers.checked_add(1)?;
        if emitter.body.registers > 512 { *reason = "register limit"; return None; }
    }
    read_feedback::append(&mut emitter.body);
    if emitter.body.code.len() > i32::MAX as usize { *reason = "bytecode address space"; return None; }
    emitter.finish_slots();
    emitter.body.compact();
    Some(emitter.body)
}

/// `OFFSCRIPT_TIER0_STATIC_SLOTS=0` keeps every variable site cached.
fn static_slots() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_TIER0_STATIC_SLOTS").is_none_or(|value| value != "0"))
}

/// Native child bodies and later tier-ups see the exact storage already used
/// by their interpreted parent, including a named expression's private Scope.
pub(crate) fn owners(translator: &mut jawsm::WasmTranslator, stubs: &[jawsm::lazy::LazyStub], bodies: &HashMap<u32, Body>) -> std::collections::BTreeMap<String, crate::bindings::Tier0Owner> {
    use crate::environments::{Binding, OuterBinding};
    use std::{collections::BTreeMap, sync::Arc};
    let mut owners = BTreeMap::new();
    let parents: HashMap<u32, tarnik_ast::Name> = stubs.iter().map(|stub| (stub.candidate, stub.function.as_str().into())).collect();
    let mut layouts = HashMap::new();
    let mut lexical_layouts = HashMap::new();
    let mut initializer_bindings = None;
    let mut creation_environments = HashMap::<_, Vec<_>>::new();
    let mut island_environments = HashMap::new();
    for (&owner, body) in bodies {
        for creation in &body.creations {
            creation_environments.entry((owner, creation.end)).or_default().push(creation);
        }
        for (_, kind, ordinal, environments, _) in &body.islands {
            island_environments.insert((owner, *kind, *ordinal), environments);
        }
    }
    for index in 0..translator.tier0_creators.len() {
        let creator = &translator.tier0_creators[index];
        let (owner, start, end, island, private_name) =
            (creator.owner, creator.start, creator.end, creator.island, creator.private_name);
        // Only the selected name becomes an owned map key.
        let function = if island.is_some() { creator.helper.clone() } else { creator.child.clone() };
        if island == Some((jawsm::lazy::TIER0_FIELD_INITIALIZER, 0)) {
            owners.insert(function, crate::bindings::Tier0Owner { parent: parents[&owner].clone(), bindings: initializer_bindings.get_or_insert_with(|| Arc::new(BTreeMap::new())).clone(), private: None, hops: 0, dynamic: false, environments: Vec::new() });
            continue;
        }
        let body = &bodies[&owner];
        let bindings = layouts.entry(owner).or_insert_with(|| {
            let mut bindings = BTreeMap::new();
            for (slot, &index) in body.scope_keys.iter().enumerate() {
                let id = translator.name_key(&body.names[index as usize]);
                let flags = (body.binding_flags[slot] & 511) as i32;
                bindings.insert(id, OuterBinding::Slot { depth: 0, slot, binding: Binding { id, flags, tdz: flags & 3 != 0 || (body.non_simple && flags & 8 != 0) }, fixed: !body.dynamic_bindings });
            }
            if body.arguments && !body.scope_keys.iter().any(|&key| &body.names[key as usize] == "arguments") {
                let id = translator.name_key("arguments");
                bindings.insert(id, OuterBinding::Slot { depth: 0, slot: body.scope_keys.len(), binding: Binding { id, flags: 4, tdz: false }, fixed: !body.dynamic_bindings });
            }
            Arc::new(bindings)
        }).clone();
        let environment_layouts = if let Some((kind, ordinal)) = island {
            island_environments[&(owner, kind, ordinal)]
        } else {
            &creation_environments[&(owner, end)].iter()
                .filter(|creation| creation.start >= start)
                .min_by_key(|creation| creation.start - start).expect("creator lexical environment").environments
        };
        let mut environments = Vec::with_capacity(environment_layouts.len());
        for &layout in environment_layouts {
            let environment = lexical_layouts.entry((owner, layout)).or_insert_with(|| {
                let mut bindings = BTreeMap::new();
                for (slot, binding) in body.layouts[layout].bindings.iter().enumerate() {
                    let id = translator.name_key(&body.names[binding.key as usize]);
                    bindings.insert(id, OuterBinding::Slot { depth: 0, slot: slot + 1, binding: Binding { id, flags: (binding.flags & 255) as i32, tdz: binding.flags & 3 != 0 }, fixed: true });
                }
                Arc::new(bindings)
            });
            environments.push(environment.clone());
        }
        let private = private_name.map(|name| {
            let text = translator.interner.resolve_expect(name).to_string();
            let id = translator.name_key(&text);
            Binding { id, flags: 17, tdz: true }
        });
        // A large factory shares one immutable layout across all creation
        // sites. In particular do not copy 6,547 bindings for each child of
        // the page bootstrap when its remaining syntax becomes supported.
        owners.insert(function, crate::bindings::Tier0Owner { parent: parents[&owner].clone(), bindings, private, hops: usize::from(private.is_some()) + environments.len() + usize::from(body.own_scope), dynamic: body.dynamic_bindings, environments });
    }
    owners
}

/// An unconditional jump (an absolute target after the opcode), which a field
/// run's ops become once its cache gives up.
pub(crate) const JUMP: u8 = Op::Jump.primary();

pub(crate) const FEEDBACK_CALL: u8 = Op::FeedbackCall.primary();
const CALL_HANDLERS: [Op; 9] = [
    Op::Call, Op::TailCall, Op::Construct, Op::CallSpread, Op::ConstructSpread,
    Op::SuperCall, Op::SuperCallSpread, Op::LexicalSuperCall, Op::LexicalSuperCallSpread,
];
pub(crate) const CALL_OPS: [u8; CALL_HANDLERS.len()] = {
    let mut bytes = [0; CALL_HANDLERS.len()];
    let mut i = 0;
    while i < bytes.len() {
        // Feedback opening and closing rewrite one byte using this displacement.
        assert!(Op::ALL[Op::FeedbackCall as usize + i].primary() == FEEDBACK_CALL + i as u8);
        bytes[i] = CALL_HANDLERS[i].primary();
        i += 1;
    }
    bytes
};

/// Only low thresholds start recording immediately. Infinite thresholds never
/// record. The heat path patches these same bytes once on opening/closing.
fn script_call_feedback_flag(body: &Body, threshold: u32) -> u32 {
    if crate::call_feedback::script::enabled() && crate::call_feedback::collecting()
        && threshold != u32::MAX && !body.no_tierup && body.deferred.is_none()
        && body.call_anchor.is_some()
    {
        HAS_SCRIPT_CALL_FEEDBACK
    } else {
        0
    }
}

pub(crate) fn ordinary_feedback_call(opcode: u8) -> bool {
    opcode == Op::Call.primary() || opcode == Op::TailCall.primary()
}

fn prepare_call_sites(code: &mut [u8], sites: &[(u32, u32)], threshold: u32, disabled: bool) {
    for &(pc, at) in sites {
        if disabled || at == u32::MAX { code[pc as usize + 8..pc as usize + 12].fill(255); }
        else if crate::call_feedback::collecting() && !crate::call_feedback::full_recording() && threshold <= 64 {
            if let Some(index) = CALL_OPS.iter().position(|op| *op == code[pc as usize]) {
                code[pc as usize] = FEEDBACK_CALL + index as u8;
            }
        }
    }
}

pub(crate) use crate::stack_traces::CALL_SITES_MAGIC;

fn call_sites_len(sites: &[(u32, u32)]) -> usize {
    let count = sites.iter().filter(|(_, at)| *at != u32::MAX).count();
    if count == 0 { 0 } else { count * 8 + 12 }
}

pub(crate) fn append_call_sites(code: &mut Vec<u8>, sites: &[(u32, u32)], anchor: Option<u32>) {
    let count = sites.iter().filter(|(_, at)| *at != u32::MAX).count();
    if count == 0 { return; }
    // A distance from the function end survives standalone deferred parsing
    // and wrapper prefixes. Outside the old suffix: stack readers keep their ABI.
    code.extend(anchor.expect("positioned calls have a source anchor").to_le_bytes());
    for &(pc, at) in sites.iter().filter(|(_, at)| *at != u32::MAX) {
        code.extend(pc.to_le_bytes());
        code.extend(at.to_le_bytes());
    }
    code.extend((count as u32).to_le_bytes());
    code.extend(CALL_SITES_MAGIC.to_le_bytes());
}

pub(crate) fn place(
    translator: &mut jawsm::WasmTranslator,
    stubs: &[jawsm::lazy::LazyStub],
    bodies: HashMap<u32, Body>,
    threshold: u32,
) -> Result<Option<(usize, usize, Vec<(u32, String)>)>> {
    place_inner(translator, stubs, bodies, threshold, false, jawsm::WasmTranslator::name_key, (0, 0), "")
}

fn place_direct(translator: &mut jawsm::WasmTranslator, stubs: &[direct::Stub], bodies: direct::Bodies, threshold: u32, names: &mut direct::NameKeys, setup_counts: (usize, usize), eval_private_names: &str) -> Result<Option<(usize, usize, Vec<(u32, String)>)>> {
    place_inner(translator, stubs, bodies, threshold, true, |translator, name| names.key(&mut translator.module, name), setup_counts, eval_private_names)
}

trait PlacementStub {
    const UNIQUE: bool = false;
    fn id(&self) -> u32;
    fn candidate(&self) -> u32;
    fn context(&self) -> Option<&jawsm::lazy::BodyContext>;
}
impl PlacementStub for jawsm::lazy::LazyStub {
    fn id(&self) -> u32 { self.id }
    fn candidate(&self) -> u32 { self.candidate }
    fn context(&self) -> Option<&jawsm::lazy::BodyContext> { self.context.as_deref() }
}
impl PlacementStub for direct::Stub {
    const UNIQUE: bool = true;
    fn id(&self) -> u32 { self.id }
    fn candidate(&self) -> u32 { self.id }
    fn context(&self) -> Option<&jawsm::lazy::BodyContext> { self.context.as_deref() }
}

trait PlacementBody {
    const COMPACT_LEAVES: bool = false;
    fn leaf(&self) -> Option<deferred::Leaf> { None }
    fn into_body(self) -> Body;
    fn placement_counts(&self, context: Option<&jawsm::lazy::BodyContext>) -> (usize, usize);
    fn placement_bytes(&self) -> usize;
    fn placement_strings(&self) -> &[Vec<u16>];
}
impl PlacementBody for Body {
    fn into_body(self) -> Body { self }
    fn placement_bytes(&self) -> usize { self.placed_code_len().next_multiple_of(4) }
    fn placement_strings(&self) -> &[Vec<u16>] { &self.strings }
    fn placement_counts(&self, context: Option<&jawsm::lazy::BodyContext>) -> (usize, usize) {
        let private = if context.is_some_and(|c| c.private_names.iter().flatten().any(|name| !name.is_empty())) {
            self.private_fixups.iter().filter(|(_, name)| name.is_empty()).count()
        } else { 0 };
        let relocations = self.fixups.len() + self.scope_keys.len() + self.layout_fixups.len() + self.jumps.len()
            + self.layouts.iter().filter(|layout| layout.frame.is_none()).map(|layout| layout.bindings.len()).sum::<usize>()
            + 1 // scope table pointer, including the empty table
            + usize::from(self.deferred.is_some() && (!self.creations.is_empty() || self.deferred_creators))
            + self.string_fixups.iter().filter(|&&offset| {
                let (_, index) = Body::operand(&self.code, offset);
                !self.strings[index].is_empty()
            }).count()
            + private;
        let names = self.names.len() + self.strings.iter().filter(|text| !text.is_empty()).count()
            + usize::from(private != 0);
        (relocations, names)
    }
}
impl PlacementBody for deferred::PreparedBody {
    const COMPACT_LEAVES: bool = true;
    fn leaf(&self) -> Option<deferred::Leaf> {
        match self { Self::Leaf(leaf) => Some(*leaf), Self::Plan(_) | Self::Full(_) => None }
    }
    fn into_body(self) -> Body { self.into_body() }
    fn placement_bytes(&self) -> usize {
        match self {
            Self::Leaf(_) => 36,
            Self::Full(body) => body.placement_bytes(),
            Self::Plan(_) => unreachable!("direct creation plans expanded before placement"),
        }
    }
    fn placement_strings(&self) -> &[Vec<u16>] {
        match self {
            Self::Full(body) => body.placement_strings(),
            Self::Leaf(_) => &[],
            Self::Plan(_) => unreachable!("direct creation plans expanded before placement"),
        }
    }
    fn placement_counts(&self, context: Option<&jawsm::lazy::BodyContext>) -> (usize, usize) {
        match self {
            Self::Leaf(_) => (1, 0),
            Self::Full(body) => body.placement_counts(context),
            Self::Plan(_) => unreachable!("direct creation plans expanded before placement"),
        }
    }
}

trait PlacementBodies<B> {
    fn len(&self) -> usize;
    fn get(&self, id: &u32) -> Option<&B>;
    fn remove(&mut self, id: &u32) -> Option<B>;
}
impl<B, S: std::hash::BuildHasher> PlacementBodies<B> for HashMap<u32, B, S> {
    fn len(&self) -> usize { self.len() }
    fn get(&self, id: &u32) -> Option<&B> { self.get(id) }
    fn remove(&mut self, id: &u32) -> Option<B> { self.remove(id) }
}

fn place_inner<B: PlacementBody, P: PlacementStub>(translator: &mut jawsm::WasmTranslator, stubs: &[P], mut bodies: impl PlacementBodies<B>, threshold: u32, native: bool, mut name_key: impl FnMut(&mut jawsm::WasmTranslator, &str) -> i32, setup_counts: (usize, usize), eval_private_names: &str) -> Result<Option<(usize, usize, Vec<(u32, String)>)>> {
    if stubs.is_empty() {
        // A script with no source functions can still have a data setup
        // program. Its empty directory reserves no guest bytes.
        return Ok((threshold != 0).then(|| (translator.module.data_offset, 0, Vec::new())));
    }
    let mut directory = vec![0; stubs.len() * 4];
    let mut patches = Vec::new();
    // Native islands resolve by site, never through closure source ranges.
    let mut creators = HashMap::<_, Vec<_>>::new();
    let mut islands = HashMap::new();
    let mut contextual_islands = std::collections::HashSet::new();
    for creator in &translator.tier0_creators {
        if let Some((kind, ordinal)) = creator.island {
            let site = (creator.owner, kind, ordinal);
            islands.insert(site, creator.helper.clone());
            if creator.derived_context { contextual_islands.insert(site); }
        } else {
            creators.entry((creator.owner, creator.end)).or_default()
                .push((creator.start, creator.helper.clone(), creator.derived_context));
        }
    }
    // Direct descriptors are unique and all bodies have finished emission.
    // Reserve their relocation output once, rather than repeatedly copying a
    // multi-megabyte vector as each body adds its operands. Native candidates
    // may alias, so keep their existing incremental placement fallback.
    let mut expected_relocations = None;
    let mut expected_names = None;
    if P::UNIQUE && translator.module.unit_data_base.is_some() {
        let mut relocations = 0;
        let mut names = 0;
        let mut placement_bytes = stubs.len() * 4;
        // Borrow distinct literals only for this sizing pass. Resolve each
        // spelling against the module/runtime once, including repeated hits.
        let mut late_names = FastSet::default();
        for stub in stubs {
            if let Some(body) = bodies.get(&stub.candidate()) {
                let (body_relocations, body_names) = body.placement_counts(stub.context());
                relocations += body_relocations + 1; // directory entry
                names += body_names;
                placement_bytes += body.placement_bytes();
                if stubs.len() >= 128 {
                    for units in body.placement_strings().iter().filter(|units| !units.is_empty()) {
                        // SAFETY: u16 has no padding or uninitialized bytes;
                        // this shared byte view has the owner's lifetime. It
                        // matches WasmTranslator::insert_data's native view.
                        let bytes = unsafe { std::slice::from_raw_parts(units.as_ptr().cast::<u8>(), units.len() * 2) };
                        if late_names.insert(units.as_slice()) && translator.module.data_offset_of(bytes).is_none() {
                            placement_bytes += bytes.len().next_multiple_of(4);
                        }
                    }
                }
            }
        }
        drop(late_names);
        expected_relocations = Some(translator.module.unit_data_relocations.len() + relocations);
        expected_names = Some(translator.module.unit_name_uses.len() + names);
        translator.module.unit_data_relocations.reserve_exact(relocations + setup_counts.0);
        translator.module.unit_name_uses.reserve_exact(names + setup_counts.1);
        // Static names and helper records are already staged. Body sizes are
        // final; leave a small setup allowance, with ordinary growth handling
        // any late names or unusual private-eval payloads.
        if stubs.len() >= 128 {
            translator.module.reserve_packed_placement(placement_bytes + setup_counts.0 * 8 + 4096);
        }
    }
    let mut bytes = 0;
    let mut placed = foldhash::HashMap::<u32, u32>::with_capacity_and_hasher(if P::UNIQUE { 0 } else { bodies.len() }, Default::default());
    if B::COMPACT_LEAVES {
        // Leaf headers have no names, layouts or operands to lower. Put them
        // in one aligned raw block, with independent counters/forwarding cells.
        // The native Body specialization eliminates this whole branch.
        let module = &mut translator.module;
        let at = (module.data_offset + 3) & !3;
        let capacity = bodies.len().checked_mul(36).context("tier0 header size overflow")?;
        ensure!(at.checked_add(capacity).is_some_and(|end| end <= i32::MAX as usize), "tier0 bytecode exceeds address space");
        if P::UNIQUE && module.packed_data().is_some() {
            let count = stubs.iter().filter(|stub| bodies.get(&stub.candidate()).and_then(PlacementBody::leaf).is_some()).count();
            if count != 0 {
                module.data_offset = at;
                module.add_raw_data_with(count * 36, |code| {
                    let mut start = 0;
                    for (index, stub) in stubs.iter().enumerate() {
                        let Some(leaf) = bodies.get(&stub.candidate()).and_then(PlacementBody::leaf) else { continue; };
                        let offset = at + start;
                        leaf.write(&mut code[start..start + 36], stub.candidate(), threshold, offset,
                            stub.context().is_some_and(|c| c.lexical_cell));
                        directory[index * 4..index * 4 + 4].copy_from_slice(&(offset as u32).to_le_bytes());
                        start += 36;
                    }
                });
                if module.unit_data_base.is_some() {
                    module.unit_data_relocations.extend((0..count).map(|index| (at + index * 36 + 24, 0)));
                }
                bytes += count * 36;
            }
        } else {
            let mut code = Vec::new();
            for (index, stub) in stubs.iter().enumerate() {
                let Some(leaf) = bodies.get(&stub.candidate()).and_then(PlacementBody::leaf) else { continue; };
                let mut write = || {
                    if code.is_empty() { code.reserve(capacity); }
                    let start = code.len();
                    let offset = at + start;
                    code.resize(start + 36, 0);
                    leaf.write(&mut code[start..], stub.candidate(), threshold, offset,
                        stub.context().is_some_and(|c| c.lexical_cell));
                    if module.unit_data_base.is_some() { module.unit_data_relocations.push((offset + 24, 0)); }
                    bytes += 36;
                    offset as u32
                };
                if P::UNIQUE {
                    directory[index * 4..index * 4 + 4].copy_from_slice(&write().to_le_bytes());
                } else {
                    placed.entry(stub.candidate()).or_insert_with(write);
                }
            }
            if !code.is_empty() {
                module.data_offset = at;
                module.add_raw_data(code);
            }
        }
    }
    // Reuse small operand tables across bodies in this placement request.
    // Large outliers are dropped after their body; at most 16 KiB survives
    // between bodies, and none survives this call.
    let mut keys = Vec::new();
    let mut literals = Vec::new();
    let mut layouts = Vec::new();
    for (index, stub) in stubs.iter().enumerate() {
        if P::UNIQUE && directory[index * 4..index * 4 + 4] != [0; 4] { continue; }
        if !P::UNIQUE {
            if let Some(offset) = placed.get(&stub.candidate()) {
                if islands.contains_key(&(stub.candidate(), jawsm::lazy::TIER0_FIELD_INITIALIZER, 0)) {
                    translator.source_table.record_tier0_initializer(stub.id(), *offset);
                }
                directory[index * 4..index * 4 + 4].copy_from_slice(&offset.to_le_bytes());
                continue;
            }
        }
        let body = bodies.remove(&stub.candidate());
        if native && body.is_none() { continue; }
        let body = body.context("tier0 stub without bytecode")?;
        let mut body = body.into_body();
        let call_feedback_flag = script_call_feedback_flag(&body, threshold);
        let final_code_len = body.placed_code_len();
        let lexical = stub.context().is_some_and(|c| c.lexical_cell);
        if lexical {
            for &at in &body.context_ops {
                let at = at as usize;
                body.code[at] = match body.code[at] {
                    n if n == Op::This.primary() => Op::DerivedThis,
                    n if n == Op::SuperBase.primary() => Op::DerivedSuperBase,
                    n if n == Op::NewTarget.primary() => Op::LexicalNewTarget,
                    n if n == Op::SuperConstructor.primary() => Op::LexicalSuperConstructor,
                    n if n == Op::SuperCall.primary() => Op::LexicalSuperCall,
                    n if n == Op::SuperCallSpread.primary() => Op::LexicalSuperCallSpread,
                    _ => unreachable!(),
                }.primary();
            }
        }
        let mut eval_names = None;
        for (at, name) in &body.private_fixups {
            if name.is_empty() {
                let (index, length) = *eval_names.get_or_insert_with(|| {
                    let mut names = eval_private_names.to_owned();
                    if let Some(context) = stub.context() {
                        for frame in &context.private_names { jawsm::push_private_frame(&mut names, frame.iter()); }
                    }
                    let units: Vec<_> = names.encode_utf16().collect();
                    let result = (body.strings.len(), units.len() as u32);
                    body.strings.push(units);
                    result
                });
                if length != 0 { body.code[*at-2] |= 128; }
                body.code[*at+4..*at+8].copy_from_slice(&length.to_le_bytes());
                body.code[*at..*at+4].copy_from_slice(&(index as u32).to_le_bytes());
                body.string_fixups.push(*at as u32);
                continue;
            }
            // Classes around this body first, then those around the eval call.
            let (depth, slot) = stub.context().and_then(|c| c.private(name)).or_else(|| {
                let own = stub.context().map_or(0, |c| c.private_names.len());
                jawsm::private_frames(eval_private_names).enumerate().find_map(|(depth, mut names)|
                    names.position(|candidate| candidate == name).map(|slot| ((own + depth) as u32, slot as u32)))
            }).context("missing private layout")?;
            body.code[*at..*at+4].copy_from_slice(&depth.to_le_bytes());
            body.code[*at+4..*at+8].copy_from_slice(&slot.to_le_bytes());
        }
        keys.clear();
        keys.extend(body.names.iter().map(|name| name_key(translator, name)));
        literals.clear();
        literals.extend(body.strings.iter().map(|units| {
            if units.is_empty() {
                -1
            } else {
                translator.insert_data(units).0
            }
        }));
        if translator.module.unit_lazy_sites.is_some() {
            translator.module.unit_name_uses.extend(keys.iter().map(|&key| (key as u32, false)));
            translator.module.unit_name_uses.extend(literals.iter().filter(|&&at| at >= 0).map(|&at| (at as u32, true)));
        }
        let relocatable = translator.module.unit_data_base.is_some();
        // Names and literals are placed now, so the body base is final.
        // Write relocations into their sole owner instead of growing a second
        // per-body vector and copying its records into the unit afterwards.
        let module = &mut translator.module;
        let at = (module.data_offset + 3) & !3;
        if relocatable && !P::UNIQUE {
            let count = body.string_fixups.len() + body.fixups.len() + body.scope_keys.len()
                + body.layout_fixups.len() + body.jumps.len() + 2
                + body.layouts.iter().filter(|layout| layout.frame.is_none()).map(|layout| layout.bindings.len()).sum::<usize>();
            module.unit_data_relocations.reserve(count);
        }
        for offset in body.string_fixups {
            let (operand, index) = Body::operand(&body.code, offset);
            if relocatable && literals[index] >= 0 { module.unit_data_relocations.push((at + operand, 0)); }
            body.code[operand..operand + 4].copy_from_slice(&literals[index].to_le_bytes());
        }
        for offset in body.fixups {
            let (operand, index) = Body::operand(&body.code, offset);
            if relocatable { module.unit_data_relocations.push((at + operand, 0)); }
            body.code[operand..operand + 4].copy_from_slice(&keys[index as usize].to_le_bytes());
        }
        body.code[..4].copy_from_slice(&u32::from(body.registers.max(1)).to_le_bytes());
        body.code[4..8].copy_from_slice(&u32::from(body.parameters).to_le_bytes());
        body.code[12..16].copy_from_slice(&(if body.no_tierup { u32::MAX } else { threshold }).to_le_bytes());
        // Source-body identity is shared by duplicate stubs; runtime tier
        // transfers carry the actual function descriptor ID separately.
        body.code[16..20].copy_from_slice(&stub.candidate().to_le_bytes());
        let scope_flags = (u32::from(lexical) << 12) | (u32::from(body.suspension) << 8) | (u32::from(body.derived_super_cell) << 11) | (u32::from(body.constructor == 2) << 10) | (u32::from(body.constructor != 0) << 7) | (u32::from(body.non_simple) << 6) | (u32::from(body.layouts.iter().any(|layout| layout.frame.is_none())) << 5) | u32::from(body.own_scope) | (u32::from(body.arguments) << 1) | (u32::from(body.arrow) << 2)
            | (u32::from(body.release_arguments) << 3) | (u32::from(body.release.iter().any(|&release| release)) << 4);
        let scope_flags = scope_flags | body.register_inputs.flags(scope_flags);
        let scope_flags = scope_flags | if body.deferred.is_some() { deferred::FLAG } else { 0 };
        let scope_flags = scope_flags | return_flag(&body.code, scope_flags, body.parameters);
        let has_param_feedback = body.deferred.is_none()
            && crate::param_feedback::recorded_params(body.parameters, body.no_tierup, body.suspension, threshold) != 0;
        let scope_flags = scope_flags
            | if has_param_feedback { HAS_PARAM_FEEDBACK | PARAM_FEEDBACK_OPEN } else { 0 };
        let scope_flags = scope_flags | call_feedback_flag;
        body.code[20..24].copy_from_slice(&scope_flags.to_le_bytes());
        body.code[28..32].copy_from_slice(&(body.scope_keys.len() as u32).to_le_bytes());
        let param_trailer = if has_param_feedback {
            crate::param_feedback::trailer_len(body.parameters, body.no_tierup, body.suspension, threshold)
        } else {
            0
        };
        ensure!(
            at.checked_add(body.code.len() + body.scope_keys.len() * 8 + param_trailer)
                .is_some_and(|end| end <= i32::MAX as usize),
            "tier0 bytecode exceeds address space"
        );
        if let Some(helper) = islands.get(&(stub.candidate(), jawsm::lazy::TIER0_FIELD_INITIALIZER, 0)) {
            translator.source_table.record_tier0_initializer(stub.id(), at as u32);
            patches.push(((at + 32) as u32, helper.clone()));
        }
        if body.deferred.is_some() && (!body.creations.is_empty() || body.deferred_creators) {
            body.code[32..36].copy_from_slice(&((at + 36) as u32).to_le_bytes());
            if relocatable { module.unit_data_relocations.push((at + 32, 0)); }
        }
        for creation in body.creations {
            let Creation { at: operand, start, end, .. } = creation;
            let creator = creators.get(&(stub.candidate(), end)).into_iter().flatten()
                .filter(|creator| creator.0 <= start)
                .min_by_key(|creator| start - creator.0)
                .with_context(|| format!("missing tier0 creator for {start}..{end}"))?;
            if creator.2 { body.code[operand - 1] = Op::DerivedClosure.primary(); }
            patches.push(((at + operand) as u32, creator.1.clone()));
        }
        for (operand, kind, ordinal, _, _) in body.islands {
            let helper = islands.get(&(stub.candidate(), kind, ordinal)).context("missing tier0 native island")?;
            if contextual_islands.contains(&(stub.candidate(), kind, ordinal)) {
                body.code[operand - 1] = (if matches!(kind, 11 | 12) { Op::DerivedPattern } else { Op::DerivedClosure }).primary();
            }
            patches.push(((at + operand) as u32, helper.clone()));
        }
        // All trailing layouts are known. Avoid geometric growth while
        // the symbolic body and final packed payload overlap.
        body.code.reserve_exact(final_code_len - body.code.len());
        leaf_reads::mark(&mut body.code);
        prepare_call_sites(&mut body.code, &body.call_sites, threshold, body.no_tierup);
        append_call_sites(&mut body.code, &body.call_sites, body.call_anchor.and_then(|anchor| body.source_end.checked_sub(anchor)));
        let scope_keys = at + body.code.len();
        body.code[24..28].copy_from_slice(&(scope_keys as u32).to_le_bytes());
        if relocatable { module.unit_data_relocations.push((at + 24, 0)); }
        for (slot, index) in body.scope_keys.into_iter().enumerate() {
            // Binding keys are positive word addresses. Reserve bit 31 in
            // this private initialization table for end-of-frame cleanup.
            let key = keys[index as usize] as u32;
            ensure!(key < 0x8000_0000, "tier0 binding key exceeds address space");
            let release = u32::from(body.release.get(slot).copied().unwrap_or(false)) << 31;
            if relocatable { module.unit_data_relocations.push((at + body.code.len(), 0x8000_0000)); }
            body.code.extend((key | release).to_le_bytes());
            body.code.extend(body.binding_flags[slot].to_le_bytes());
        }
        if has_param_feedback {
            crate::param_feedback::append_trailer(&mut body.code, body.parameters, body.no_tierup, body.suspension, threshold);
        }
        layouts.clear();
        layouts.reserve(body.layouts.len());
        for layout in &body.layouts {
            layouts.push(at + body.code.len());
            if layout.frame.is_some() { continue; }
            body.code.extend(layout.count().to_le_bytes());
            for binding in &layout.bindings {
                let key = keys[binding.key as usize] as u32 | (u32::from(binding.release) << 31);
                if relocatable { module.unit_data_relocations.push((at + body.code.len(), 0x8000_0000)); }
                body.code.extend(key.to_le_bytes());
                body.code.extend(binding.flags.to_le_bytes());
            }
        }
        for offset in body.layout_fixups {
            let (operand, layout) = Body::operand(&body.code, offset);
            if relocatable { module.unit_data_relocations.push((at + operand, 0)); }
            body.code[operand..operand+4].copy_from_slice(&(layouts[layout] as u32).to_le_bytes());
        }
        for jump in body.jumps {
            let jump = jump as usize;
            if relocatable { module.unit_data_relocations.push((at + jump, 0)); }
            let target = u32::from_le_bytes(body.code[jump..jump + 4].try_into().unwrap());
            body.code[jump..jump + 4].copy_from_slice(&(target + at as u32).to_le_bytes());
        }
        ensure!(at + body.code.len() <= i32::MAX as usize, "tier0 layouts exceed address space");
        bytes += body.code.len();
        module.data_offset = at;
        module.add_raw_data(body.code);
        if !P::UNIQUE { placed.insert(stub.candidate(), at as u32); }
        directory[index * 4..index * 4 + 4].copy_from_slice(&(at as u32).to_le_bytes());
        if keys.capacity() > 1024 { keys = Vec::new(); }
        if literals.capacity() > 1024 { literals = Vec::new(); }
        if layouts.capacity() > 1024 { layouts = Vec::new(); }
    }
    let module = &mut translator.module;
    let at = (module.data_offset + 3) & !3;
    module.data_offset = at;
    if module.unit_data_base.is_some() {
        module.unit_data_relocations.extend(directory.chunks_exact(4).enumerate()
            .filter(|(_, word)| *word != [0, 0, 0, 0])
            .map(|(index, _)| (at + index * 4, 0)));
    }
    module.add_raw_data(directory);
    debug_assert!(expected_relocations.is_none_or(|expected| expected == module.unit_data_relocations.len()),
        "direct relocation sizing must match placement");
    debug_assert!(expected_names.is_none_or(|expected| expected == module.unit_name_uses.len()),
        "direct name-use sizing must match placement");
    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "offscript-tier0: {} interpreted bodies, {bytes} header/bytecode bytes, {} directory bytes",
            stubs.len(),
            stubs.len() * 4
        );
    }
    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!("offscript-tier0-creators: {} native creation helpers", translator.tier0_creators.iter().filter(|creator| creator.island.is_none()).count());
        eprintln!("offscript-tier0-islands: {} native expression helpers", translator.tier0_creators.iter().filter(|c| c.island.is_some_and(|(kind, _)| kind != jawsm::lazy::TIER0_FIELD_INITIALIZER)).count());
        eprintln!("offscript-tier0-fields: {} class initializer helpers", translator.tier0_creators.iter().filter(|c| c.island == Some((jawsm::lazy::TIER0_FIELD_INITIALIZER, 0))).count());
        let stat = |index: usize| direct_eval::CLASS_STATS[index].load(std::sync::atomic::Ordering::Relaxed);
        eprintln!("offscript-tier0-classes: {} interpreted class definitions, {} implicit base and {} implicit derived constructors, {} literal instance fields in runs, {} instance field initialiser functions",
            stat(0), stat(1), stat(2), stat(3), stat(4));
    }
    Ok(Some((at, stubs.len(), patches)))
}

pub(crate) fn share_creators(module: &mut WatModule, patches: &mut Vec<(u32, String)>, creators: &[jawsm::lazy::Tier0Creator], implicit_constructors: &[String], script_roots: bool) -> Result<()> {
    class_methods::share_implicit(module, implicit_constructors)?;
    let removed = recipes::lower(module, patches, creators, script_roots)?;
    // Removed names make WatModule's rename-compatible lookup scan every
    // remaining function. Reuse the removal set across the native passes.
    let native = || creators.iter().filter(|creator| !removed.contains(&creator.helper));
    class_methods::outline(module, native())?;
    class_recipes::outline(module, native())?;
    creators::share(module, patches, native())
}

pub(crate) fn prepare_creators(module: &mut WatModule, patches: &mut Vec<(u32, String)>, creators: &mut Vec<jawsm::lazy::Tier0Creator>, implicit_constructors: &mut Vec<String>, script_roots: bool) -> Result<()> {
    class_methods::share_implicit(module, implicit_constructors)?;
    let removed = recipes::lower(module, patches, creators, script_roots)?;
    creators.retain(|creator| !removed.contains(&creator.helper));
    let live: std::collections::HashSet<_> = module.functions().into_iter().map(|function| function.name.as_str()).collect();
    implicit_constructors.retain(|name| live.contains(name.as_str()));
    Ok(())
}

pub(crate) fn patch_creators(module: &mut WatModule, patches: &[(u32, String)], function_tables: bool) {
        if !patches.is_empty() {
            let mut patch = WatFunction::new("fs_tier0_patch_creators");
            if function_tables {
                for (address, helper) in patches {
                    patch.add_instructions(vec![module.data_address(*address as i32), W::ref_func(format!("${helper}")), W::I32Store(None)]);
                }
            } else {
                let base = patch.add_local("$base", T::I32);
                patch.add_instruction(W::Identifier(crate::allocator::flat_body(&format!("ref.null any i32.const {} table.grow $fs_tier0_creators local.tee {base} i32.const -1 i32.eq if unreachable end", patches.len()))));
                for (index, (address, helper)) in patches.iter().enumerate() {
                    if module.unit_data_base.is_some() {
                        patch.add_instruction(module.data_address(*address as i32));
                        patch.add_instruction(W::Identifier(crate::allocator::flat_body(&format!("local.get {base} i32.const {index} i32.add i32.store local.get {base} i32.const {index} i32.add"))));
                    } else {
                        patch.add_instruction(W::Identifier(crate::allocator::flat_body(&format!("i32.const {address} local.get {base} i32.const {index} i32.add i32.store local.get {base} i32.const {index} i32.add"))));
                    }
                    patch.add_instructions(vec![W::ref_func(format!("${helper}")), W::struct_new("$fs_tier0_creator")]);
                    patch.add_instruction(W::Identifier(crate::allocator::flat_body("table.set $fs_tier0_creators")));
                }
            }
            module.add_function(patch);
        }

}

pub(crate) fn place_creator_codes(module: &mut WatModule) -> Result<()> {
    creators::place_codes(module)
}

pub(crate) fn eval_root(module: &mut WatModule) -> Result<Option<u32>> {
    recipes::eval_root(module)
}

pub(crate) fn install_recipes(module: &mut WatModule, function_tables: bool) -> Result<()> {
    recipes::install(module, function_tables)
}

/// The scalar call pass clones the generic call protocol. Rewrite its final
/// forwarding call only after cloning and installing exceptional cleanup.
pub(crate) fn tail_forward_property_calls(module: &mut WatModule) {
    use tarnik_ast::WatInstruction as W;
    // A computed access can re-enter this interpreter through a Proxy trap.
    // These last calls forward their result unchanged. Drop their adapter
    // frames before the re-entry, including on a throwing trap.
    for (caller, target) in [
        ("get_property_or_array_value", "$fs_get_property_or_array_value_general"),
        // Its complete body, behind an entry of src/runtime_entries.rs.
        ("get_property_or_array_value_general", "$fs_get_property_or_array_value_general"),
        ("get_property_value_str", "$get_property_value"),
        ("call_function", "$fs_call_explicit"),
        ("set_property_value_str", "$set_property_value"),
        ("fs_proxy_set", "$fs_proxy_set_with_record"),
        ("fs_proxy_get", "$fs_proxy_get_with_record"),
        ("fs_proxy_get_with_record", "$fs_proxy_get_trapped"),
    ] {
        if let Some(function) = module.get_function_mut(caller) {
            let mut body = function.body.borrow_mut();
            if let Some(index) = body.windows(2).position(|pair| {
                matches!(pair, [W::Call(name), W::Return] if name == target)
            }) {
                body.splice(index..index + 2, [W::ReturnCall(target.into())]);
            } else if matches!(body.last(), Some(W::Call(name)) if name == target) {
                *body.last_mut().unwrap() = W::ReturnCall(target.into());
            }
        }
    }
}

pub(crate) fn install(module: &mut WatModule, scalar: bool, function_tables: bool) -> Result<()> {
    runtime::install(module, scalar, function_tables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        JavascriptOptions,
        lazy::LazyOptions,
        units::{self, Variant, testing},
    };

    #[test]
    fn equality_dispatch_resumes_at_the_extended_prefix() {
        // Prototype's secondary byte equals primary Return. WithEnter's equals
        // primary JumpFalse. Both consumers must see the comparison result.
        let source = r#"function probe(a, b) {
            let object = { __proto__: a === b };
            with (a === b) { object.value = a === b; }
            return [Object.getPrototypeOf(object) === Object.prototype, object.value].join("/");
        }"#;
        let body = deferred::emit(source, jawsm::lazy::LazyKind::Declaration, false).unwrap();
        for consumer in [Op::Prototype, Op::WithEnter] {
            let mut wire = Vec::new();
            consumer.emit(&mut wire);
            assert_eq!(wire[0], Op::ESCAPE);
            // Equal has one u16 register operand.
            assert!(body.code.windows(3 + wire.len()).any(|w|
                w[0] == Op::Equal.primary() && w[3..] == wire
            ), "expected Equal immediately before {consumer:?}");
        }
        let program = format!("{source} console.log(probe(1,1), probe(1,2));");
        let policy = LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
        let artifact = units::on_compiler_thread(||
            units::runtime(Variant::Script, Default::default())?
                .compile_lazy_program(&[&program], &policy)
        ).unwrap();
        let (store, _, result) = testing::start(Default::default(), &artifact.wasm, true);
        assert_eq!(result.unwrap(), 0);
        assert_eq!(store.data().stdout, b"true/true true/false\n");
    }

    #[test]
    fn returned_closures_release_uncaptured_scope_values() {
        let live = |size, threshold| {
            let source = include_str!("../tests/js/tier0-factory-scope-lifetime.js").replace("var allocationSize = 1;", &format!("var allocationSize = {size};"));
            let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, Default::default())?.compile_lazy_program(&[&source, "__fsDrain();"], &policy)).unwrap();
            let (mut store, _, result) = testing::start(Default::default(), &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-factory-scope-lifetime.stdout"));
            store.gc(None).unwrap();
            store.gc_heap_allocated_bytes()
        };
        for threshold in [u32::MAX, 2] {
            let small = live(1, threshold);
            let large = live(65_536, threshold);
            eprintln!("tier0 factory retained heap: threshold={threshold} small={small} large={large}");
            assert!(large <= small + 4096, "uncaptured buffers retained: {small} -> {large}");
        }
    }

    #[test]
    fn class_island_self_names_do_not_retain_unused_static_buffers() {
        let live = |size, threshold| {
            let source = include_str!("../tests/js/tier0-island-class-lifetime.js").replace("var allocationSize = 1;", &format!("var allocationSize = {size};"));
            let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, Default::default())?.compile_lazy_program(&[&source, "__fsDrain();"], &policy)).unwrap();
            let (mut store, _, result) = testing::start(Default::default(), &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-island-class-lifetime.stdout"));
            store.gc(None).unwrap();
            store.gc_heap_allocated_bytes()
        };
        let mut deltas = Vec::new();
        for threshold in [0, u32::MAX, 2] {
            let small = live(1, threshold);
            let large = live(65_536, threshold);
            eprintln!("tier0 class retained heap: threshold={threshold} small={small} large={large}");
            deltas.push(large.saturating_sub(small));
        }
        assert!(deltas[1] <= 4096, "interpreter retained unused class buffers: {}", deltas[1]);
        // The native tier currently retains unused root lexical class cells.
        // Promotion must not retain more than the matched eager control.
        assert!(deltas[2] <= deltas[0] + 4096, "tier-up increased native retention");
    }

    #[test]
    fn interpreted_factory_and_bigint_generator_stay_interpreted() {
        let source = include_str!("../tests/js/tier0-factory-native-child.js");
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            let policy = LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], &policy)).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().functions(), 2, "factory and interpreted child both have descriptors");
            let (mut store, instance, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-factory-native-child.stdout"));
            assert_eq!(instance.get_global(&mut store, "global/fs_tier0_entries").unwrap().get(&mut store).i32(), Some(9));
            assert_eq!(store.data().embedded.dynamic.as_ref().unwrap().lazy_translation_attempts, 0,
                "BigInt generator bodies no longer need first-call native compilation");
        }
    }

    #[test]
    fn one_shot_backedges_wait_for_another_entry_without_osr() {
        let source = include_str!("../tests/js/tier0-once-loop.js");
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            let policy = LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], &policy)).unwrap();
            let (mut store, instance, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-once-loop.stdout"));
            assert_eq!(instance.get_global(&mut store, "global/fs_tier0_entries").unwrap().get(&mut store).i32(), Some(3));
            assert_eq!(store.data().embedded.dynamic.as_ref().unwrap().lazy_translation_attempts, 0,
                "a single invocation cannot use its compiled body without OSR");
        }
    }

    #[test]
    fn tier_boundaries_execute_and_tier_up() {
        // Test the JS regression sources through real units, asserting guest
        // entry counts and actual host compilation rather than fallback output.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            for threshold in [0, u32::MAX, 2] {
                for source in [
                    include_str!("../tests/js/tier0-lazy-parse.js"),
                    include_str!("../tests/js/tier0-boundaries.js"),
                    include_str!("../tests/js/tier0-class-super.js"),
                    include_str!("../tests/js/tier0-class-constructors.js"),
                    include_str!("../tests/js/tier0-class-context.js"),
                    include_str!("../tests/js/tier0-class-body-context.js"),
                    include_str!("../tests/js/tier0-fallback.js"),
                    include_str!("../tests/js/tier0-control.js"),
                    include_str!("../tests/js/tier0-objects.js"),
                    include_str!("../tests/js/tier0-arguments.js"),
                    include_str!("../tests/js/tier0-shared-tail.js"),
                    include_str!("../tests/js/tier0-arrows.js"),
                    include_str!("../tests/js/tier0-factories.js"),
                    include_str!("../tests/js/tier0-lexical.js"),
                    include_str!("../tests/js/tier0-pattern-bindings.js"),
                    include_str!("../tests/js/tier0-native-islands.js"),
                    include_str!("../tests/js/tier0-statement-islands.js"),
                    include_str!("../tests/js/tier0-outer-scope.js"),
                    include_str!("../tests/js/tier0-syntax.js"),
                    include_str!("../tests/js/tier0-iteration-handlers.js"),
                    include_str!("../tests/js/tier0-spread-patterns.js"),
                    include_str!("../tests/js/tier0-parameter-tdz.js"),
                    include_str!("../tests/js/tier0-template-context.js"),
                    include_str!("../tests/js/tier0-factory-template-sites.js"),
                ] {
                    eprintln!(
                        "tier0 focused: optimize={} threshold={threshold}",
                        options.optimize_bindings
                    );
                    let policy = LazyOptions {
                        tier_threshold: Some(threshold),
                        batch_bytes: 1,
                        ..Default::default()
                    };
                    // A concurrent corpus/replay run must not prewarm this
                    // focused cold-compilation proof's native body cache.
                    let source = format!("// focused tier0 {nonce}\n{source}");
                    let artifact = units::on_compiler_thread(|| {
                        units::runtime(Variant::Script, options)?
                            .compile_lazy_program(&[&source, "__fsDrain();"], &policy)
                    })
                    .unwrap();
                    let program = artifact.lazy_program.as_ref().unwrap();
                    if threshold != 0 {
                        assert!(program.functions() > 0, "non-vacuous selection");
                        if source.contains("tier0 class context ok") {
                            assert!(program.functions() > 1, "class members have interpreted descriptors");
                            assert!((0..program.functions()).all(|id| program.contexts.get(&(id as u32)).is_none_or(|context| context.preparation.is_none())),
                                "class context needs no deferred native preparation");
                        }
                        if source.contains("tier0 class body context ok") {
                            for snippet in ["operations(o)", "#method(v)", "outer()", "constructor(n) {\n    var self", "() => super(...[n])"] {
                                assert!((0..program.functions()).any(|id| {
                                    let candidate = &program.function(id).unwrap().candidate;
                                    source[candidate.start as usize..candidate.end as usize].starts_with(snippet)
                                }), "body selected: {snippet}");
                            }
                            assert!((0..program.functions()).any(|id| program.contexts.get(&(id as u32)).is_some_and(|c| c.lexical_cell)), "lexical cells recorded");
                            assert!((0..program.functions()).any(|id| program.contexts.get(&(id as u32)).is_some_and(|c| !c.private_names.is_empty())), "private layouts recorded");
                            let bytes = crate::lazy::encode(program);
                            let decoded = crate::lazy::decode(&bytes).expect("context descriptors round trip");
                            assert_eq!(crate::lazy::encode(&decoded), bytes);
                        }
                        if source.contains("class Twice extends Base") {
                            assert!((0..program.functions()).any(|id| program.function(id).unwrap().candidate.kind == jawsm::lazy::LazyKind::DerivedConstructor), "derived constructors selected");
                            assert!((0..program.functions()).any(|id| program.function(id).unwrap().candidate.kind == jawsm::lazy::LazyKind::BaseConstructor), "base constructors selected");
                        }
                    }
                    // Enable profiling before execution so cold native-only
                    // descriptors can be distinguished from heat promotion.
                    let linked = testing::linked(Variant::Script, options);
                    let module = wasmtime::Module::new(testing::engine(), &artifact.wasm).unwrap();
                    let linker = crate::host::linker(testing::engine()).unwrap();
                    let mut store = wasmtime::Store::new(testing::engine(), crate::host::Host::default());
                    let (instance, entry) = units::instantiate(&mut store, &linker, &linked.module, &module).unwrap();
                    crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
                    store.data_mut().embedded.enable_lazy_profiling(true);
                    let result = entry.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap().call(&mut store, ());
                    assert_eq!(
                        result.unwrap_or_else(|error| panic!("{error:#}; stdout: {}", String::from_utf8_lossy(&store.data().stdout))),
                        0,
                        "{}",
                        String::from_utf8_lossy(&store.data().stdout)
                    );
                    let read = |store: &mut wasmtime::Store<crate::host::Host>, name| {
                        instance
                            .get_global(&mut *store, name)
                            .unwrap()
                            .get(store)
                            .i32()
                            .unwrap()
                    };
                    let entries = read(&mut store, "global/fs_tier0_entries");
                    assert_eq!(
                        read(&mut store, "global/fs_tier0_top"),
                        0,
                        "all frames popped"
                    );
                    if threshold == 0 {
                        assert_eq!(entries, 0);
                    } else {
                        assert!(entries > 0, "actual interpreter entries: {entries}");
                    }
                    let attempts = store
                        .data()
                        .embedded
                        .dynamic
                        .as_ref()
                        .unwrap()
                        .lazy_translation_attempts;
                    if threshold == 2 {
                        assert!(attempts > 0, "actual tier-1 compilation: {attempts}");
                    } else {
                        assert_eq!(attempts, 0, "zero first-use native work");
                        let totals = &store.data().embedded.lazy_totals;
                        assert_eq!(totals.heat_promotions, 0, "no below-threshold promotion");
                        assert_eq!(totals.first_use_body_compilations, 0, "all cold bodies interpret");
                        assert_eq!(totals.first_use_compilations, 0);
                        let profiles = store.data_mut().embedded.take_lazy_profiles();
                        let directory = read(&mut store, "global/fs_tier0_directory") as usize;
                        let memory = instance.get_memory(&mut store, "memory").unwrap();
                        let bytes = memory.data(&store);
                        for profile in profiles {
                            let at = directory + (profile.namespace + profile.function) as usize * 4;
                            assert_eq!(u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()), 0,
                                "bytecode-backed functions must never compile below threshold");
                        }
                    }
                    eprintln!("tier0 focused evidence: entries={entries} compilations={attempts}");
                    if source.contains("tier0 pattern bindings ok") {
                        assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-pattern-bindings.stdout"));
                    }
                    if source.contains("tier0 lexical ok") {
                        assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-lexical.stdout"));
                    }
                    for (marker, expected) in [
                        ("tier0 class super ok", include_str!("../tests/js/tier0-class-super.stdout")),
                        ("tier0 class constructors ok", include_str!("../tests/js/tier0-class-constructors.stdout")),
                        ("tier0 class context ok", include_str!("../tests/js/tier0-class-context.stdout")),
                        ("tier0 class body context ok", include_str!("../tests/js/tier0-class-body-context.stdout")),
                        ("tier0 native islands ok", include_str!("../tests/js/tier0-native-islands.stdout")),
                        ("tier0 statement islands ok", include_str!("../tests/js/tier0-statement-islands.stdout")),
                        ("tier0 outer scope ok", include_str!("../tests/js/tier0-outer-scope.stdout")),
                    ] {
                        if source.contains(marker) { assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected); }
                    }
                    if source.contains("tier0 syntax ok") {
                        assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-syntax.stdout"));
                    }
                    if source.contains("head${x}tail") {
                        assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-factory-template-sites.stdout"));
                    } else {
                        assert!(store.data().stdout.ends_with(b" ok\n"));
                    }
                }
            }
        }
    }

    #[test]
    fn suspension_boundaries_keep_old_frames_interpreted() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            for threshold in [0, u32::MAX, 2] {
                for (source, expected) in [
                    (include_str!("../tests/js/tier0-suspension.js"), include_str!("../tests/js/tier0-suspension.stdout")),
                    (include_str!("../tests/js/tier0-suspension-control.js"), include_str!("../tests/js/tier0-suspension-control.stdout")),
                    (include_str!("../tests/js/tier0-suspension-async.js"), include_str!("../tests/js/tier0-suspension-async.stdout")),
                    (include_str!("../tests/js/tier0-suspension-pattern-close.js"), include_str!("../tests/js/tier0-suspension-pattern-close.stdout")),
                ] {
                    let source = format!("// suspension boundary {nonce}\n{source}");
                    let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                    let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, options)?.compile_lazy_program(&[&source, "__fsDrain();"], &policy)).unwrap();
                    let (mut store, instance, result) = testing::start(options, &artifact.wasm, true);
                    assert_eq!(result.unwrap(), 0);
                    assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected);
                    let read = |store: &mut wasmtime::Store<crate::host::Host>, name| instance.get_global(&mut *store, name).unwrap().get(store).i32().unwrap();
                    let entries = read(&mut store, "global/fs_tier0_entries");
                    assert_eq!(read(&mut store, "global/fs_tier0_top"), 0);
                    assert_eq!(entries == 0, threshold == 0);
                    let attempts = store.data().embedded.dynamic.as_ref().unwrap().lazy_translation_attempts;
                    assert_eq!(attempts == 0, threshold != 2);
                }
            }
        }
    }

    #[test]
    fn contextual_data_entries_do_not_compile_on_first_use() {
        for (fixture, expected) in [
            (include_str!("../tests/js/tier0-eval-contexts.js"), include_str!("../tests/js/tier0-eval-contexts.stdout")),
            (include_str!("../tests/js/tier0-initializer-contexts.js"), include_str!("../tests/js/tier0-initializer-contexts.stdout")),
        ] {
            let body = fixture.split_once("// tier0-context-source\n").unwrap().1
                .split_once("// tier0-context-end").unwrap().0;
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let source = format!("// direct contexts {nonce}\nvar __tier0InitializerChecks = true;\n{body}");
            for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
                for threshold in [u32::MAX, 2] {
                    let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                    let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, options)?
                        .compile_lazy_program(&[&source, "__fsDrain();"], &policy)).unwrap();
                    let (store, _, result) = testing::start(options, &artifact.wasm, true);
                    assert_eq!(result.unwrap(), 0);
                    assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected);
                    let attempts = store.data().embedded.dynamic.as_ref().unwrap().lazy_translation_attempts;
                    if threshold == u32::MAX { assert_eq!(attempts, 0, "contextual data entry never compiles cold"); }
                    else { assert!(attempts > 0, "other contextual functions still promote"); }
                }
            }
        }
    }

    #[test]
    fn suspension_unstarted_async_generators_release_parameters() {
        let live = |size, threshold| {
            let source = include_str!("../tests/js/tier0-suspension-retention.js").replace("var allocationSize = 1;", &format!("var allocationSize = {size};"));
            let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, Default::default())?.compile_lazy_program(&[&source, "__fsDrain();"], &policy)).unwrap();
            let (mut store, _, result) = testing::start(Default::default(), &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-suspension-retention.stdout"));
            store.gc(None).unwrap();
            store.gc_heap_allocated_bytes()
        };
        for threshold in [0, u32::MAX, 2] {
            let small = live(1, threshold);
            let large = live(65_536, threshold);
            eprintln!("unstarted async generator retained: threshold={threshold} small={small} large={large}");
            assert!(large <= small + 4096, "completed parameter buffers retained: {small} -> {large}");
        }
    }

    /// Exercise the existing corpus through linked units, where both tiers
    /// share a runtime. The ordinary js_regressions target uses whole modules
    /// and cannot establish interpreter coverage just by setting an env var.
    #[test]
    #[ignore = "full threshold-mode JS corpus; run explicitly for tier0 changes"]
    fn tier0_js_corpus() {
        let threshold = threshold()
            .unwrap()
            .expect("set OFFSCRIPT_TIER_THRESHOLD");
        let mut paths: Vec<_> = std::fs::read_dir("tests/js")
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "js"))
            .collect();
        paths.sort();
        if let Ok(filters) = std::env::var("OFFSCRIPT_TIER0_CORPUS_FILTER") {
            paths.retain(|path| {
                filters
                    .split(',')
                    .any(|filter| path.to_string_lossy().contains(filter))
            });
            assert!(!paths.is_empty(), "empty corpus filter");
        }
        let mut cases = 0;
        let census = census_enabled();
        let mut dispatch_counts = [0u64; Op::ALL.len()];
        let mut total_entries = 0;
        let mut total_compiles = 0;
        let mut failures = Vec::new();
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            for path in &paths {
                let source = std::fs::read_to_string(path).unwrap();
                if crate::oxc_native::stats() {
                    eprintln!("offscript-oxc-native: source={} optimize={}", path.display(), options.optimize_bindings);
                }
                let policy = LazyOptions {
                    tier_threshold: Some(threshold),
                    batch_bytes: 1,
                    ..Default::default()
                };
                let artifact = units::on_compiler_thread(|| {
                    units::runtime(Variant::Script, options)?
                        .compile_lazy_program(&[&source, "__fsDrain();"], &policy)
                });
                let artifact = match artifact {
                    Ok(artifact) => artifact,
                    Err(error) => {
                        failures.push(format!("{} compile: {error:#}", path.display()));
                        continue;
                    }
                };
                let linked = testing::linked(Variant::Script, options);
                let module = wasmtime::Module::new(testing::engine(), &artifact.wasm).unwrap();
                let linker = crate::host::linker(testing::engine()).unwrap();
                let mut store =
                    wasmtime::Store::new(testing::engine(), crate::host::Host::default());
                let (instance, unit) =
                    units::instantiate(&mut store, &linker, &linked.module, &module).unwrap();
                crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
                crate::shared_memory::enable(&mut store, &instance).unwrap();
                let run = unit
                    .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap();
                let result = run.call(&mut store, ());
                let output = String::from_utf8_lossy(&store.data().stdout);
                if !matches!(result, Ok(0)) {
                    failures.push(format!(
                        "{} optimize={} run: {result:?}; {output}",
                        path.display(),
                        options.optimize_bindings
                    ));
                } else if let Ok(expected) = std::fs::read_to_string(path.with_extension("stdout"))
                {
                    if output != expected {
                        failures.push(format!(
                            "{} optimize={} stdout: {output:?} != {expected:?}",
                            path.display(),
                            options.optimize_bindings
                        ));
                    }
                }
                if census {
                    for (i, (_, count)) in opcode_counts(&mut store, instance).into_iter().enumerate() {
                        dispatch_counts[i] += count;
                    }
                }
                total_entries += i64::from(
                    instance
                        .get_global(&mut store, "global/fs_tier0_entries")
                        .unwrap()
                        .get(&mut store)
                        .i32()
                        .unwrap(),
                );
                let top = instance
                    .get_global(&mut store, "global/fs_tier0_top")
                    .unwrap()
                    .get(&mut store)
                    .i32()
                    .unwrap();
                if top != 0 {
                    failures.push(format!("{} leaked {top} registers", path.display()));
                }
                total_compiles += store
                    .data()
                    .embedded
                    .dynamic
                    .as_ref()
                    .unwrap()
                    .lazy_translation_attempts;
                cases += 1;
            }
        }
        if census {
            for (op, count) in Op::ALL.iter().zip(dispatch_counts) { eprintln!("dispatch {op:?} {count}"); }
        }
        eprintln!(
            "tier0 corpus: threshold={threshold} cases={cases} interpreter_entries={total_entries} compilations={total_compiles} failures={}",
            failures.len()
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

fn wasm_counts(wasm: &[u8]) -> Result<(usize, usize, usize)> {
    let (mut code_bytes, mut code_functions, mut data_bytes) = (0, 0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            wasmparser::Payload::CodeSectionEntry(body) => {
                code_bytes += body.get_binary_reader().bytes_remaining();
                code_functions += 1;
            }
            wasmparser::Payload::DataSection(data) => {
                for segment in data {
                    data_bytes += segment?.data.len();
                }
            }
            _ => {}
        }
    }
    Ok((code_bytes, code_functions, data_bytes))
}
pub(crate) fn report_wasm(wasm: &[u8]) -> Result<()> {
    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_none() {
        return Ok(());
    }
    let (code_bytes, code_functions, data_bytes) = wasm_counts(wasm)?;
    eprintln!(
        "offscript-tier0-coverage: {}",
        serde_json::json!({"scripts":[],"wasm_bytes":wasm.len(),"code_bytes":code_bytes,"code_functions":code_functions,"data_bytes":data_bytes})
    );
    Ok(())
}
pub(crate) fn report_tierup(wasm: &[u8], spans: &[(u32, u32, u32)]) -> Result<()> {
    let (code_bytes, code_functions, data_bytes) = wasm_counts(wasm)?;
    eprintln!(
        "offscript-tier0-tierup: {}",
        serde_json::json!({"sources":spans,"wasm_bytes":wasm.len(),"code_bytes":code_bytes,"code_functions":code_functions,"data_bytes":data_bytes})
    );
    Ok(())
}
