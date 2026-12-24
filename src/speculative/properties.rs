//! Guarded compact own-data reads for optimized Tier 0 bodies.
//!
//! The site is the live 32-byte cell of the `Get` instruction, shared with
//! the interpreter and the native readers (src/lookups.rs). Word 24 is the
//! receiver's shape id + 1 only after the runtime proved `name` an own data
//! property of that shape, with its slot in word 28. Accessors store the
//! negated word, and the low halves of inherited and primitive records are
//! disjoint from those of wide shape words, so comparing the whole word
//! admits own data only. Shapes are immutable and their ids never reused.
use tarnik_ast::{Name, WasmType as T, WatFunction, WatInstruction as W};

/// Opcode and name operand before the cell.
const SITE: u32 = 5;

/// Replaces the receiver in `$spec_acc` with its property, or branches to
/// `$spec_deopt` with `$spec_acc` unchanged, for the interpreter's `Get`.
/// `pc` is the offset of that `Get` from the record, header included.
///
/// Reads with the same `known_receiver` share one receiver and shape check.
/// An id must therefore name one dynamic value: nothing that can change a
/// property map, and no new value (a loop iteration's, say), may come between
/// its reads. The first read must dominate every later read.
pub(super) fn get(
    f: &mut WatFunction,
    pc: u32,
    known_receiver: Option<u16>,
    record: &str,
) -> Vec<W> {
    let shape_at = pc + SITE + 24;
    let slot_at = pc + SITE + 28;
    f.add_local_exact("$spec_prop_object", T::r#ref("$Object"));
    // Only ordinary objects: a Proxy, typed array or other exotic object has
    // an internal value. Leaves the shape word on the stack.
    let guard = "(block $spec_prop_case (result (ref $Object))
           local.get $spec_acc br_on_cast $spec_prop_case anyref (ref $Object)
           drop br $spec_deopt)
         local.tee $spec_prop_object struct.get $Object $value
         ref.is_null i32.eqz br_if $spec_deopt
         local.get $spec_prop_object struct.get $PropertyMap $shape br_on_null $spec_deopt
         struct.get $PropertyShape $id i32.const 1 i32.add";
    let Some(id) = known_receiver else {
        return raw(&format!(
            "{guard}
             local.get {record} i32.load offset={shape_at} i32.ne br_if $spec_deopt
             local.get $spec_prop_object struct.get $PropertyMap $values
             local.get {record} i32.load offset={slot_at}
             array.get $PropertyValuesArray local.set $spec_acc"
        ));
    };
    // The values array is stable with the shape, so a repeated read needs
    // neither the object nor its shape. A miss exits the entire region.
    let word = Name::from(format!("$spec_prop_word_{id}"));
    let values = Name::from(format!("$spec_prop_values_{id}"));
    let repeated = f.locals.contains_key(&word);
    let check = if repeated {
        String::new()
    } else {
        f.add_local_exact(word.clone(), T::I32);
        f.add_local_exact(values.clone(), T::ref_null("$PropertyValuesArray"));
        format!(
            "{guard} local.set {word}
         local.get $spec_prop_object struct.get $PropertyMap $values local.set {values}"
        )
    };
    raw(&format!(
        "{check}
         local.get {word} local.get {record} i32.load offset={shape_at} i32.ne br_if $spec_deopt
         local.get {values} local.get {record} i32.load offset={slot_at}
         array.get $PropertyValuesArray local.set $spec_acc"
    ))
}

fn raw(body: &str) -> Vec<W> {
    vec![W::Identifier(crate::allocator::flat_body(body))]
}
