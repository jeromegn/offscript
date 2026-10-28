# Private class elements: design

## Current gap

Lowering in `vendor/jawsm/src/lib.rs` derives private keys from the interned
spelling (`private_field_offset`). Reads, writes, and private method calls then
use ordinary property helpers. Thus `#x` is shared across classes with that
spelling, does not have a reliable brand check, and occupies the ordinary
property namespace. Private method lowering also does not preserve getter/setter
kind; `BinaryInPrivate` is not lowered.

## Identity and storage model

Resolve private names lexically during compilation. Every class body owns a
private-name environment; its entries are descriptor identities, not strings.
Nested class bodies have child environments and can refer to an outer private
name only where lexical resolution selects it. A same-spelled declaration in
the inner class shadows that outer binding. The compiler should reject duplicate
declarations except the permitted getter/setter pair, and reject unresolved
private references before emitting code.

Descriptor identity at a class *site* is not enough. Each evaluation of a class
declaration or expression creates a fresh runtime class-private environment and
fresh brand identities. References in methods and field initializers resolve to
the descriptor slot in the environment captured by that particular class
evaluation. Evaluating one class expression twice therefore gives distinct
brands, even though both executions use the same generated code. Repeated
construction from one evaluated class reuses that class's brands.

Keep private elements in hidden own slots / brand storage, separate from
ordinary properties and prototype lookup. Public properties named `x`, strings
derived from `#x`, symbols, proxies, and inherited properties must never alias
or satisfy a private access. A compact per-object private slot vector indexed by
the class environment's descriptor layout is a reasonable starting point; use a
general identity-aware fallback where inheritance, nested environments, or
dynamic class evaluation make a flat index insufficient. Private methods and
accessors need descriptors too, not public prototype properties. An accessor
pair shares one private name and has independently optional getter and setter
callables.

Static descriptors brand only the exact class constructor object. Instance
descriptors brand instances initialized by that class; superclass instances
retain their superclass brands, and subclass initialization adds subclass
brands after `super()` returns. A derived class does not inherit the base
class's private names merely through its prototype chain. Base instance
elements initialize before the base constructor body; derived instance elements
initialize after successful `super()` and before the derived constructor body.
Static private methods and accessors are installed before static field and
block initializers execute; the latter run in source order on that exact
constructor. Instance private methods and accessors likewise become available
before instance field initializers run.

Private get/set/call operations check the relevant brand and throw TypeError on
an invalid receiver. `#x in value` evaluates `value` once, performs the
spec-required object validation, and tests for the resolved descriptor's brand
without invoking a getter or searching prototypes. It returns a Boolean only
for an eligible object; primitive behavior follows the language's specified
error semantics. The `in` operation uses the same per-evaluation descriptor
identity as ordinary private access.

## Tests and staged implementation

Use behavioral tests rather than symbol-offset or spelling-specific shortcuts.
At minimum cover: two same-site class-expression evaluations; same spelling in
unrelated classes; nested same-spelling shadowing and access to an outer name;
public `x` and inherited `x` not satisfying `#x`; forged/inherited private
method names rejected; private getter/setter pairing and read/write failures;
static receiver branding; `#x in` true/false/error cases; and base/derived
initialization order, including a throwing `super()` path. Add focused
Test262 coverage from `test/language/expressions/class/elements/private-methods`,
`private-accessor-name`, private field and static-field directories, and the
`in` operator's private-name cases. The existing ignored regression in
`tests/class_computed_field_names.rs` is a useful seed, not sufficient coverage.

Safe vertical slices:

1. Add lexical private-name resolution and descriptor metadata, including
   duplicate validation and getter/setter pairing; retain compile-time
   diagnostics for unsupported syntax rather than panicking.
2. Add fresh per-evaluation class-private environments and hidden instance
   slots for fields, then brand-checked get/set. Cover distinct evaluations,
   shadowing, public-name separation, and superclass initialization.
3. Add private methods and accessors through the same identity/storage API,
   including exact receiver checks and static constructor brands.
4. Lower `#x in value` through the descriptor brand-check operation and add
   focused conformance coverage for invalid operands and evaluation order.

Keep the storage API independent of the current ordinary-property map so future
optimizations can change its representation without changing semantics. Measure
per-instance slot cost and initialization work against classes with no private
elements and with small/large private layouts before choosing a denser layout.
