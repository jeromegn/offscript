//! A short inherited data read uses the same two scalar words as a compact
//! own read. A compact receiver shape or a watched dictionary proves
//! absence on the receiver. Prototype identity and the mutation epoch
//! guard a live slot one or two links away. Sites keep no GC references.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

fn reader(name: &str) -> WatFunction {
    let mut f = WatFunction::new(name);
    for (arg, ty) in [("$target", T::Anyref), ("$name", T::I32), ("$site", T::I32)] {
        f.add_param(arg, &ty);
    }
    f.add_result(T::Anyref);
    f
}

fn tail(entry: &str) -> [W; 4] {
    [
        W::local_get("$target"),
        W::local_get("$name"),
        W::local_get("$site"),
        W::return_call(entry),
    ]
}

// Names without an inherited primary retain the original miss. Splitting
// this test keeps whole-program own-slot hits small enough to inline.
pub(super) fn whole_miss() -> WatFunction {
    let mut f = reader("fs_whole_read_miss");
    // Keep Function receivers on their cached path without enlarging the
    // compact Object entry. Constructor-heavy code reads .prototype here.
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        "(block $other
           global.get $fs_lookup_cache_enabled i32.eqz br_if $other
           local.get $name i32.const 0 i32.le_s br_if $other
           (block $function_case (result (ref $Function))
             local.get $target br_on_cast $function_case anyref (ref $Function) drop br $other)
           local.get $name local.get $site return_call $fs_read_function_at)
         local.get $site i32.load offset=8 i32.const -32 i32.le_s
         if local.get $target local.get $name local.get $site return_call $fs_read_view_accessor_at end
         local.get $site i32.load offset=24 i32.const 65535 i32.gt_s
         if local.get $target local.get $name local.get $site return_call $fs_read_prototype_site end",
    )));
    for op in tail("$fs_read_named_property_miss") {
        f.add_instruction(op);
    }
    f
}

// The anchor is the first prototype for a compact receiver, or the watched
// receiver for a dictionary. Both the register interpreter and native readers
// guard its identity, the epoch, and the optional next link with this proof.
// An epoch miss must resume lookup at the original receiver.
pub(super) fn watched_holder(holder: &str, anchor: &str, plan: &str, stale: &str) -> String {
    format!("local.tee {holder} struct.get $PropertyMap $identity i32.const 536870911 i32.and {anchor} i32.ne br_if $miss
        {plan} i32.const 7 i32.shr_u global.get $fs_watch_epoch i32.ne
        if {stale} end
        local.get {holder} ref.as_non_null {plan} i32.const 64 i32.and i32.eqz br_if $held
        struct.get $Object $own_prototype br_on_cast $held anyref (ref $Object) drop br $miss")
}

fn data_slot() -> &'static str {
    "(block $shape_ok (result (ref $PropertyShape))
       local.get $holder struct.get $PropertyMap $shape br_on_non_null $shape_ok
       local.get $site i32.const 0 i32.store offset=24 br $miss)
     struct.get $PropertyShape $id
     local.get $site i32.load offset=28 local.tee $plan i32.const 16 i32.shr_u i32.ne
     if local.get $site i32.const 0 i32.store offset=24 br $miss end
     local.get $holder struct.get $PropertyMap $values local.get $plan i32.const 65535 i32.and
     array.get $PropertyValuesArray return"
}

fn own_dictionary(slot_load: &str) -> String {
    format!("local.get $object struct.get $PropertyMap $size
     local.get $site {slot_load} local.tee $slot i32.le_u br_if $miss
     local.get $object struct.get $PropertyMap $entries local.get $slot array.get $PropertyEntriesArray
     br_on_null $miss local.tee $property struct.get $Property $key local.get $name i32.ne br_if $miss
     local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $miss
     local.get $property struct.get $Property $value return")
}

// The compact leaf is emitted once per kind of reader in the unit. Put the
// other receiver types out of line to preserve inlining in small JS bodies.
pub(super) fn entry(name: &str, general: &str) -> WatFunction {
    let mut f = reader(name);
    for (local, ty) in [
        ("$object", T::r#ref("$Object")),
        ("$holder", T::r#ref("$Object")),
        ("$shape", T::r#ref("$PropertyShape")),
        ("$slot_word", T::I32),
        ("$anchor_id", T::I32),
        ("$slot", T::I32),
        ("$property", T::ref_null("$Property")),
    ] {
        f.add_local_exact(local, ty);
    }
    // Read the two halves of the primary word directly. The high half
    // is the anchor ID, zero for an own layout and -1 for an accessor.
    // Identity excludes the three PropertyMap flag bits. Accessor slots
    // have epoch zero, which cannot match a watch epoch. On a stale
    // record the full miss rechecks the receiver before following links.
    let watched = watched_holder("$holder", "local.get $anchor_id", "local.get $slot_word",
        "local.get $target local.get $name local.get $site return_call $fs_read_stale_site");
    let own_dictionary = own_dictionary("i32.load");
    // Method receivers usually reach a recorded inherited holder. Keep
    // the method entry's specialized chain fallback on a packed miss.
    let compact_miss = if general == "$fs_read_method_at" {
        "br_if $miss".to_string()
    } else {
        let neg = compact_negative_absence("$object", "$shape", "$slot", "$name", "$site", "$anchor_id", "ref.null any return");
        // Store `shape_word` in `$slot` before the compare so negative-absence
        // can reuse it without recomputing `shape.id + 1`.
        // Note: on the miss branch, `$anchor_id` is dead and reused as scratch.
        format!("if
           {neg}
           local.get $object local.get $shape local.get $name local.get $site return_call $fs_read_compact_miss
         end")
    };
    let compact_shape_word = if general == "$fs_read_method_at" {
        "local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add"
    } else {
        "local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add local.tee $slot"
    };
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $special
           (block $miss
             (block $obj (result (ref $Object))
               local.get $target br_on_cast $obj anyref (ref $Object) drop br $special)
             local.tee $object struct.get $Object $value
             (block $ordinary (param anyref)
               br_on_null $ordinary
               ref.test (ref $RegExpRecord) br_if $ordinary
               local.get $object struct.get $Object $value ref.test (ref $CollectionTable) br_if $ordinary
               local.get $object struct.get $Object $value ref.test (ref $WeakCollection) i32.eqz br_if $miss)
             local.get $site i32.load16_s offset=26 local.set $anchor_id
             local.get $site i32.load offset=28 local.set $slot_word
             (block $held (result (ref $Object))
               (block $anchor (result (ref $Object))
                 (block $dictionary
                   local.get $object struct.get $PropertyMap $shape br_on_null $dictionary
                   {compact_shape_word}
                   local.get $site i32.load16_u offset=24 i32.ne {compact_miss}
                   local.get $object local.get $anchor_id i32.eqz br_if $held
                   struct.get $Object $own_prototype
                   br_on_cast $anchor anyref (ref $Object) drop br $miss)
                 local.get $site i32.load16_u offset=24 i32.const 65532 i32.ne
                 if {own_dictionary} end
                 local.get $object)
               {watched})
             struct.get $PropertyMap $values local.get $slot_word i32.const 63 i32.and
             array.get $PropertyValuesArray return)
           local.get $target local.get $name local.get $site return_call {general})"
    ))));
    for op in tail("$fs_other_read_site") {
        f.add_instruction(op);
    }
    f
}

// The runtime's method entry. One frame serves the receivers that used to
// pass through up to three: Objects, Maps, Sets, WeakMaps and WeakSets by the
// cell's own, watched or direct-prototype record, and Functions (own statics
// plus inherited Function.prototype methods like call/apply/bind), Arrays and
// strings by a slot hint. Each arm proves that the receiver lacks the name (or
// owns it), then reads the holder's live value, so a replaced, deleted or
// redefined method needs no invalidation here. It writes nothing. Every miss
// tail-calls `general` or `fs_read_function_at`.
pub(super) fn runtime_method_entry(name: &str, general: &str) -> WatFunction {
    runtime_method_entry_with_mega(name, general, false, "return_call $fs_call_getter")
}

pub(super) fn runtime_method_entry_with_mega(
    name: &str,
    general: &str,
    mega_ic: bool,
    call_getter: &str,
) -> WatFunction {
    let mut f = reader(name);
    for (local, ty) in [
        ("$object", T::r#ref("$Object")),
        ("$function", T::r#ref("$Function")),
        ("$array", T::r#ref("$Array")),
        ("$map", T::r#ref("$PropertyMap")),
        ("$shape", T::r#ref("$PropertyShape")),
        ("$property", T::r#ref("$Property")),
        ("$value", T::Anyref),
        ("$word", T::I32),
        ("$plan", T::I32),
        ("$hint", T::I32),
    ] {
        f.add_local_exact(local, ty);
    }
    if mega_ic {
        f.add_local_exact("$mega_table", T::r#ref("$MegamorphicTable"));
        f.add_local_exact("$mega_proto", T::r#ref("$Object"));
        f.add_local_exact("$mega_slot", T::I32);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        &runtime_method_body(mega_ic, call_getter),
    )));
    f.add_instruction(W::local_get("$target"));
    f.add_instruction(W::local_get("$name"));
    f.add_instruction(W::local_get("$site"));
    f.add_instruction(W::return_call(general));
    f
}

pub(super) const MEGA_HASH_SHAPE: i32 = 0x9E37_79B1_u32 as i32;
pub(super) const MEGA_HASH_NAME: i32 = 0x85EB_CA6B_u32 as i32;
pub(super) const MEGA_TABLE_WORDS: i32 = 2048 * 4;

/// Direct-mapped 2,048-entry (8,192 `i32`s) index into `$fs_megamorphic_table`:
/// `(((shape_word * 0x9E3779B1) ^ (name * 0x85EBCA6B)) >>> 21) << 2`.
pub(super) fn megamorphic_index(shape_word: &str, name: &str) -> String {
    format!(
        "local.get {shape_word} i32.const {MEGA_HASH_SHAPE} i32.mul
         local.get {name} i32.const {MEGA_HASH_NAME} i32.mul i32.xor
         i32.const 21 i32.shr_u i32.const 2 i32.shl"
    )
}

/// Frameless probe of `$fs_megamorphic_table` (`[key_word, name, tag_or_proto_shape, slot]`).
/// For empty compact receivers (`shape_word == 1 && object.$size == 0`), `key_word` is
/// `-proto_shape_word` (`<= -2`) so zero-field instances of distinct prototypes do not collide.
/// Handles:
/// - `tag == 0`: own plain/unattributed data slot -> `object.$values[slot]`
/// - `tag > 1` (`proto_shape_word`): depth-1 compact prototype data/method slot
///   (`proto.$key_filter == tag` fast path, or `proto.$value == null && proto.$shape.$id + 1 == tag`
///   for ES6 class prototypes with non-enumerable `constructor`) -> `proto.$values[slot]`
/// - `tag == -2`: own accessor getter slot -> `AccessorMethod.$get` via `call_getter` on `receiver`
/// - `tag < -2` (`-(proto_shape_id + 3)`): depth-1 prototype accessor getter slot ->
///   `AccessorMethod.$get` via `call_getter` on `receiver`
pub(super) fn megamorphic_probe(
    object: &str,
    receiver: &str,
    shape_word: &str,
    name: &str,
    table_local: &str,
    proto_local: &str,
    idx_local: &str,
    tag_local: &str,
    slot_local: &str,
    call_getter: &str,
) -> String {
    let index = megamorphic_index(tag_local, name);
    format!(
        "(block $mega_miss
           global.get $fs_megamorphic_table br_on_null $mega_miss local.set {table_local}
           local.get {name} i32.const 0 i32.le_s br_if $mega_miss
           local.get {shape_word} local.tee {tag_local} i32.const 1 i32.eq
           if
             local.get {object} struct.get $PropertyMap $size br_if $mega_miss
             (block $mega_ep (result (ref $Object))
               local.get {object} struct.get $Object $own_prototype
               br_on_cast $mega_ep anyref (ref $Object) drop br $mega_miss)
             local.tee {proto_local} struct.get $Object $key_filter local.tee {slot_local}
             i32.const 1 i32.le_s
             if
               local.get {proto_local} struct.get $Object $value ref.is_null i32.eqz br_if $mega_miss
               local.get {proto_local} struct.get $PropertyMap $shape br_on_null $mega_miss
               struct.get $PropertyShape $id i32.const 1 i32.add local.tee {slot_local}
               i32.const 1 i32.le_s br_if $mega_miss
             end
             i32.const 0 local.get {slot_local} i32.sub local.set {tag_local}
           end
           local.get {table_local}
           {index} local.tee {idx_local}
           array.get $MegamorphicTable local.get {tag_local} i32.ne br_if $mega_miss
           local.get {table_local} local.get {idx_local} i32.const 1 i32.add
           array.get $MegamorphicTable local.get {name} i32.ne br_if $mega_miss
           local.get {table_local} local.get {idx_local} i32.const 2 i32.add
           array.get $MegamorphicTable local.set {tag_local}
           local.get {table_local} local.get {idx_local} i32.const 3 i32.add
           array.get $MegamorphicTable local.set {slot_local}
           local.get {tag_local} i32.eqz
           if
             local.get {object} struct.get $PropertyMap $values local.get {slot_local}
             array.get $PropertyValuesArray return
           end
           local.get {tag_local} i32.const 1 i32.gt_s
           if
             (block $mega_p1 (result (ref $Object))
               local.get {object} struct.get $Object $own_prototype
               br_on_cast $mega_p1 anyref (ref $Object) drop br $mega_miss)
             local.tee {proto_local} struct.get $Object $key_filter local.get {tag_local} i32.ne
             if
               local.get {proto_local} struct.get $Object $value ref.is_null i32.eqz br_if $mega_miss
               local.get {proto_local} struct.get $PropertyMap $shape br_on_null $mega_miss
               struct.get $PropertyShape $id i32.const 1 i32.add local.get {tag_local} i32.ne br_if $mega_miss
             end
             local.get {proto_local} struct.get $PropertyMap $values local.get {slot_local}
             array.get $PropertyValuesArray return
           end
           local.get {tag_local} i32.const -2 i32.eq
           if
             (block $mega_own_acc (result (ref $AccessorMethod))
               local.get {object} struct.get $PropertyMap $values local.get {slot_local}
               array.get $PropertyValuesArray
               br_on_cast $mega_own_acc anyref (ref $AccessorMethod) drop br $mega_miss)
             struct.get $AccessorMethod $get
             (block $mega_own_get (param (ref null $Function)) (result (ref $Function))
               br_on_non_null $mega_own_get
               ref.null any return)
             local.get {receiver} {call_getter}
           end
           local.get {tag_local} i32.const -2 i32.lt_s
           if
             (block $mega_p2 (result (ref $Object))
               local.get {object} struct.get $Object $own_prototype
               br_on_cast $mega_p2 anyref (ref $Object) drop br $mega_miss)
             local.tee {proto_local} struct.get $Object $value ref.is_null i32.eqz br_if $mega_miss
             local.get {proto_local} struct.get $PropertyMap $shape br_on_null $mega_miss
             struct.get $PropertyShape $id i32.const 3 i32.add local.get {tag_local} i32.add br_if $mega_miss
             (block $mega_proto_acc (result (ref $AccessorMethod))
               local.get {proto_local} struct.get $PropertyMap $values local.get {slot_local}
               array.get $PropertyValuesArray
               br_on_cast $mega_proto_acc anyref (ref $AccessorMethod) drop br $mega_miss)
             struct.get $AccessorMethod $get
             (block $mega_proto_get (param (ref null $Function)) (result (ref $Function))
               br_on_non_null $mega_proto_get
               ref.null any return)
             local.get {receiver} {call_getter}
           end )"
    )
}

fn runtime_method_body(mega_ic: bool, call_getter: &str) -> String {
    // `$entry` and `$compact` take a map that holds the name if its live key
    // at `$hint` is the name. The Object arm reaches `$entry` only, with a
    // dictionary; the others choose between the two forms.
    let form = "local.get $map local.get $map struct.get $PropertyMap $shape ref.is_null br_if $entry br $compact";
    let first_prototype = "(block $first (result (ref $Object))
             local.get $object struct.get $Object $own_prototype
             br_on_cast $first anyref (ref $Object) drop br $miss)";
    // Everything fs_plain_object_value rejects (and all typed arrays).
    let plain = ["$ProxyRecord", "$Uint8ArrayRecord", "$String", "$StaticString"]
        .map(|ty| format!("local.get $value ref.test (ref {ty}) br_if $miss"))
        .join(" ");
    let key_bit = inline_key_bit("$name");
    let mega_fallback = if mega_ic {
        let probe = megamorphic_probe(
            "$object",
            "$object",
            "$word",
            "$name",
            "$mega_table",
            "$mega_proto",
            "$plan",
            "$hint",
            "$mega_slot",
            call_getter,
        );
        format!(
            "local.get $site i32.load offset=24 local.get $site i32.load offset=8 i32.or
             i32.eqz br_if $miss
             {probe}
             br $miss"
        )
    } else {
        "br $miss".to_string()
    };
    let object = format!("
      local.tee $object struct.get $Object $key_filter local.tee $word
      i32.const 1 i32.sub i32.const 1073741823 i32.lt_u
      if
        local.get $word local.get $site i32.load offset=24 i32.eq
        if
          local.get $object struct.get $PropertyMap $values
          local.get $site i32.load offset=28 array.get $PropertyValuesArray return
        end
      end
      local.get $object struct.get $Object $value
      (block $plain (param anyref)
        local.tee $value ref.is_null br_if $plain
        local.get $value ref.test (ref $CollectionTable) br_if $plain
        local.get $value ref.test (ref $WeakCollection) br_if $plain
        {plain})
      (block $dictionary
        local.get $object struct.get $PropertyMap $shape br_on_null $dictionary
        local.tee $shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $word
        (block $direct
          local.get $site i32.load offset=24 local.tee $hint local.get $word i32.eq
          if
            local.get $object struct.get $PropertyMap $values
            local.get $site i32.load offset=28 array.get $PropertyValuesArray return
          end
          local.get $hint i32.const 65535 i32.and local.get $word i32.ne br_if $direct
          {first_prototype}
          local.tee $object struct.get $PropertyMap $identity i32.const 536870911 i32.and
          local.get $hint i32.const 16 i32.shr_s i32.ne br_if $miss
          local.get $site i32.load offset=28 local.tee $plan i32.const 7 i32.shr_u
          global.get $fs_watch_epoch i32.ne br_if $miss
          (block $held
            local.get $plan i32.const 64 i32.and i32.eqz br_if $held
            {first_prototype}
            local.set $object)
          local.get $object struct.get $PropertyMap $values
          local.get $plan i32.const 63 i32.and array.get $PropertyValuesArray return)
        (block $direct_miss
          local.get $site i32.load offset=20 i32.const 1 i32.ne br_if $direct_miss
          local.get $site i32.load offset=8 local.tee $hint local.get $word i32.ne
          if
            local.get $hint i32.const 0 i32.le_s br_if $direct_miss
            local.get $shape struct.get $PropertyShape $filter {key_bit}
            i64.and i64.const 0 i64.ne br_if $direct_miss
          end
          (block $first_direct (result (ref $Object))
            local.get $object struct.get $Object $own_prototype
            br_on_cast $first_direct anyref (ref $Object) drop br $direct_miss)
          local.tee $map struct.get $PropertyMap $value ref.is_null i32.eqz br_if $direct_miss
          local.get $site i32.load offset=4 local.set $hint
          (block $dictionary_holder
            local.get $map struct.get $PropertyMap $shape br_on_null $dictionary_holder
            struct.get $PropertyShape $id i32.const 1 i32.add
            local.get $site i32.load offset=16 i32.ne br_if $direct_miss
            local.get $map struct.get $PropertyMap $values local.get $hint
            array.get $PropertyValuesArray return)
          local.get $map br $entry)
        {mega_fallback})
      local.get $object
      local.get $site i32.load local.set $hint");
    // A Function's own property (`Object.keys`) or inherited Function.prototype
    // method (`f.call`, `f.apply`, `f.bind`) when mark -7 proved a non-metadata
    // name in single-realm mode.
    let function = format!("
          local.tee $function struct.get $Function $home_object ref.test (ref $ProxyRecord) br_if $miss
          (block $fn_proto
            (block $own (result (ref $PropertyMap))
              local.get $function struct.get $Function $properties
              br_on_cast $own anyref (ref $PropertyMap) drop br $fn_proto)
            local.set $map
            local.get $function struct.get $Function $builtin i32.const 96 i32.and i32.const 64 i32.eq br_if $miss
            (block $own_read
              local.get $site i32.load offset=8 i32.const -7 i32.ne br_if $own_read
              global.get $fs_realm_count br_if $own_read
              local.get $map struct.get $PropertyMap $shape br_on_null $own_read
              struct.get $PropertyShape $filter {key_bit} i64.and i64.const 0 i64.eq br_if $fn_proto)
            local.get $site i32.load local.set $hint {form})
          local.get $site i32.load offset=8 i32.const -7 i32.ne br_if $miss
          global.get $fs_realm_count br_if $miss
          (block $proto_fn (result (ref $Function))
            local.get $function struct.get $Function $own_prototype
            br_on_cast $proto_fn anyref (ref $Function) drop br $miss)
          local.tee $function struct.get $Function $home_object ref.test (ref $ProxyRecord) br_if $miss
          (block $proto_map (result (ref $PropertyMap))
            local.get $function struct.get $Function $properties
            br_on_cast $proto_map anyref (ref $PropertyMap) drop br $miss)
          local.set $map local.get $site i32.load offset=4 local.set $hint {form}");
    // The -2 and -3 marks prove that the name is neither `length` nor an
    // index (fs_read_primitive_holder_fill), hence no own property of a
    // string, nor of an Array without a map of named ones.
    let primitive = format!("
        (block $holder (result (ref $Object))
          (block $string
            (block $array_case (result (ref $Array))
              local.get $target br_on_cast $array_case anyref (ref $Array) drop br $string)
            local.tee $array struct.get $Array $properties ref.is_null i32.eqz br_if $miss
            local.get $site i32.load offset=8 i32.const -2 i32.ne br_if $miss
            local.get $array struct.get $Array $own_prototype
            br_on_cast $holder anyref (ref $Object) drop br $miss)
          local.get $site i32.load offset=8 i32.const -3 i32.ne br_if $miss
          (block $text
            local.get $target ref.test (ref $String) br_if $text
            local.get $target ref.test (ref $StaticString) i32.eqz br_if $miss)
          global.get $global_string_prototype br_on_null $miss)
        local.tee $map struct.get $PropertyMap $value ref.test (ref $ProxyRecord) br_if $miss
        local.get $site i32.load offset=4 local.set $hint {form}");
    format!("
      (block $miss
       (block $compact (result (ref $PropertyMap))
        (block $entry (result (ref $PropertyMap))
         (block $object_case (result (ref $Object))
          local.get $target br_on_cast $object_case anyref (ref $Object) drop
          (block $primitive
           (block $function_case (result (ref $Function))
            local.get $target br_on_cast $function_case anyref (ref $Function) drop br $primitive)
           {function})
          {primitive})
         {object})
        local.set $map
        local.get $hint local.get $map struct.get $PropertyMap $size i32.ge_u br_if $miss
        local.get $map struct.get $PropertyMap $entries local.get $hint array.get $PropertyEntriesArray
        br_on_null $miss local.tee $property
        struct.get $Property $key local.get $name i32.ne br_if $miss
        local.get $property struct.get $Property $flags i32.const 24 i32.and br_if $miss
        local.get $property struct.get $Property $value return)
       local.set $map
       local.get $hint local.get $map struct.get $PropertyMap $size i32.ge_u br_if $miss
       (block $layout (result (ref $PropertyShape))
        local.get $map struct.get $PropertyMap $shape br_on_non_null $layout br $miss)
       struct.get $PropertyShape $keys local.get $hint array.get $I32Array local.get $name i32.ne br_if $miss
       local.get $map struct.get $PropertyMap $values local.get $hint array.get $PropertyValuesArray
       local.tee $value ref.test (ref $AccessorMethod) br_if $miss
       local.get $value return)
      (block $not_function
       (block $function_case (result (ref $Function))
        local.get $target br_on_cast $function_case anyref (ref $Function) drop br $not_function)
       local.get $name local.get $site return_call $fs_read_function_at)")
}

// Compact own and depth-1 watched-prototype method leaf (<= 50 CLIF ops so
// small callers inline it). Accepts ordinary objects, collections, weak
// collections, and RegExps; tail-calls `general` on miss.
pub(super) fn unit_method_entry(name: &str, general: &str) -> WatFunction {
    let mut f = reader(name);
    for (local, ty) in [
        ("$holder", T::r#ref("$Object")),
        ("$val", T::Anyref),
        ("$plan", T::I32),
        ("$anchor_id", T::I32),
    ] {
        f.add_local_exact(local, ty);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        "(block $miss
           (block $obj (result (ref $Object))
             local.get $target br_on_cast $obj anyref (ref $Object) drop br $miss)
           local.tee $holder struct.get $Object $value
           (block $ordinary (param anyref)
             br_on_null $ordinary
             local.tee $val ref.test (ref $CollectionTable) br_if $ordinary
             local.get $val ref.test (ref $WeakCollection) br_if $ordinary
             local.get $val ref.test (ref $RegExpRecord) i32.eqz br_if $miss)
           local.get $holder struct.get $PropertyMap $shape br_on_null $miss
           struct.get $PropertyShape $id i32.const 1 i32.add
           local.get $site i32.load16_u offset=24 i32.ne br_if $miss
           local.get $site i32.load16_s offset=26 local.set $anchor_id
           local.get $site i32.load offset=28 local.set $plan
           (block $held (result (ref $Object))
             (block $anchor (result (ref $Object))
               local.get $holder local.get $anchor_id i32.eqz br_if $held
               struct.get $Object $own_prototype
               br_on_cast $anchor anyref (ref $Object) drop br $miss)
             local.tee $holder struct.get $PropertyMap $identity i32.const 536870911 i32.and
             local.get $anchor_id i32.ne br_if $miss
             local.get $plan i32.const 7 i32.shr_u global.get $fs_watch_epoch i32.ne
             if
               local.get $site i32.const 0 i32.store offset=24
               local.get $site i32.const 0 i32.store offset=8
               br $miss
             end
             local.get $plan i32.const 64 i32.and br_if $miss
             local.get $holder)
           struct.get $PropertyMap $values local.get $plan i32.const 63 i32.and
           array.get $PropertyValuesArray return)",
    )));
    for op in tail(general) {
        f.add_instruction(op);
    }
    f
}

// Non-inlined unit-local method fast path for large promoted functions
// (above Wasmtime's 50-CLIF-op small-callee limit so calling it from large
// bodies stays a 5-byte direct intra-module call with zero inline bloat).
// Handles plain Objects, Collections (Set/Map), WeakCollections, RegExps
// (own + depth-1/depth-2 watched prototypes), plus Strings and Arrays.
pub(super) fn unit_method_large_entry(name: &str, general: &str) -> WatFunction {
    let mut f = reader(name);
    for (local, ty) in [
        ("$holder", T::r#ref("$Object")),
        ("$array", T::r#ref("$Array")),
        ("$val", T::Anyref),
        ("$plan", T::I32),
        ("$anchor_id", T::I32),
    ] {
        f.add_local_exact(local, ty);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $miss
           (block $non_object
             (block $obj (result (ref $Object))
               local.get $target br_on_cast $obj anyref (ref $Object) drop br $non_object)
             local.tee $holder struct.get $Object $value
             (block $ordinary (param anyref)
               br_on_null $ordinary
               local.tee $val ref.test (ref $CollectionTable) br_if $ordinary
               local.get $val ref.test (ref $WeakCollection) br_if $ordinary
               local.get $val ref.test (ref $AnyrefArray) br_if $ordinary
               local.get $val ref.test (ref $RegExpRecord) i32.eqz br_if $miss)
             local.get $holder struct.get $PropertyMap $shape br_on_null $miss
             struct.get $PropertyShape $id i32.const 1 i32.add
             local.get $site i32.load16_u offset=24 i32.ne br_if $miss
             local.get $site i32.load16_s offset=26 local.set $anchor_id
             local.get $site i32.load offset=28 local.set $plan
             (block $held (result (ref $Object))
               (block $anchor (result (ref $Object))
                 local.get $holder local.get $anchor_id i32.eqz br_if $held
                 struct.get $Object $own_prototype
                 br_on_cast $anchor anyref (ref $Object) drop br $miss)
               local.tee $holder struct.get $PropertyMap $identity i32.const 536870911 i32.and
               local.get $anchor_id i32.ne br_if $miss
               local.get $plan i32.const 7 i32.shr_u global.get $fs_watch_epoch i32.ne
               if
                 local.get $site i32.const 0 i32.store offset=24
                 local.get $site i32.const 0 i32.store offset=8
                 br $miss
               end
               local.get $holder local.get $plan i32.const 64 i32.and i32.eqz br_if $held
               struct.get $Object $own_prototype
               br_on_cast $held anyref (ref $Object) drop br $miss)
             struct.get $PropertyMap $values local.get $plan i32.const 63 i32.and
             array.get $PropertyValuesArray return)
           (block $proto_held (result (ref $Object))
             (block $array_case (result (ref $Array))
               local.get $target br_on_cast $array_case anyref (ref $Array) drop
               local.get $site i32.load offset=24 i32.const 131069 i32.ne br_if $miss
               local.get $target ref.test (ref $String)
               local.get $target ref.test (ref $StaticString) i32.or i32.eqz br_if $miss
               global.get $global_string_prototype br_on_null $miss br $proto_held)
             local.tee $array struct.get $Array $properties ref.is_null i32.eqz br_if $miss
             local.get $site i32.load offset=24 i32.const 131070 i32.ne br_if $miss
             global.get $global_array_prototype br_on_null $miss local.set $holder
             (block $proto_eq (result (ref null eq))
               local.get $array struct.get $Array $own_prototype
               br_on_cast $proto_eq anyref (ref null eq) drop br $miss)
             local.get $holder ref.eq i32.eqz br_if $miss
             local.get $holder)
           local.set $holder {slot})",
        slot = data_slot(),
    ))));
    for op in tail(general) {
        f.add_instruction(op);
    }
    f
}

// Fast Array/String method leaf (~35 CLIF ops, <= 3 WasmGC struct checks by
// using the typed `(ref null $Object)` globals `$global_array_prototype` and
// `$global_string_prototype`), staying under Wasmtime's small-callee limit.
pub(super) fn unit_array_method_entry(name: &str, general: &str) -> WatFunction {
    let mut f = reader(name);
    for (local, ty) in [
        ("$holder", T::r#ref("$Object")),
        ("$array", T::r#ref("$Array")),
        ("$plan", T::I32),
    ] {
        f.add_local_exact(local, ty);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $miss
           (block $held (result (ref $Object))
             (block $array_case (result (ref $Array))
               local.get $target br_on_cast $array_case anyref (ref $Array) drop
               local.get $site i32.load offset=24 i32.const 131069 i32.ne br_if $miss
               local.get $target ref.test (ref $String)
               local.get $target ref.test (ref $StaticString) i32.or i32.eqz br_if $miss
               global.get $global_string_prototype br_on_null $miss br $held)
             local.tee $array struct.get $Array $properties ref.is_null i32.eqz br_if $miss
             local.get $site i32.load offset=24 i32.const 131070 i32.ne br_if $miss
             global.get $global_array_prototype br_on_null $miss local.set $holder
             (block $proto_eq (result (ref null eq))
               local.get $array struct.get $Array $own_prototype
               br_on_cast $proto_eq anyref (ref null eq) drop br $miss)
             local.get $holder ref.eq i32.eqz br_if $miss
             local.get $holder)
           local.set $holder {slot})",
        slot = data_slot(),
    ))));
    for op in tail(general) {
        f.add_instruction(op);
    }
    f
}

// Arrays with named own properties already have a PropertyMap. A recorded
// non-index, non-length name can go straight to it. Dictionaries validate
// their live key/flags. Compact holders validate the immutable shape.
fn other_entry(length: Option<i32>) -> WatFunction {
    let length_case = |body: &str| {
        length.map_or_else(String::new, |key| {
            format!("local.get $name i32.const {key} i32.eq if {body} end")
        })
    };
    let mut f = reader("fs_other_read_site");
    for (local, ty) in [
        ("$object", T::r#ref("$Object")),
        ("$holder", T::r#ref("$Object")),
        ("$array", T::r#ref("$Array")),
        ("$property", T::ref_null("$Property")),
        ("$slot", T::I32),
        ("$plan", T::I32),
    ] {
        f.add_local_exact(local, ty);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $miss
           (block $held (result (ref $Object))
             (block $dict (result (ref $Object))
               local.get $target br_on_cast $dict anyref (ref $Object) drop
               (block $function (result (ref $Function))
                 local.get $target br_on_cast $function anyref (ref $Function) drop
                 (block $array_case (result (ref $Array))
                   local.get $target br_on_cast $array_case anyref (ref $Array) drop
                   local.get $target ref.test (ref $String)
                   local.get $target ref.test (ref $StaticString) i32.or i32.eqz br_if $miss
                   {string_length}
                   local.get $site i32.load offset=24 i32.const 131069 i32.ne br_if $miss
                   global.get $global_string_prototype br_on_cast $held anyref (ref $Object) drop br $miss)
                 local.set $array
                 {array_length}
                 local.get $site i32.load offset=24 local.tee $plan i32.const 131067 i32.eq
                 if
                   local.get $array struct.get $Array $properties br_on_null $miss local.set $object
                   (block $array_dict
                     local.get $object struct.get $PropertyMap $shape br_on_null $array_dict
                     drop local.get $object br $held)
                   {array_dictionary}
                 end
                 local.get $plan i32.const 131070 i32.ne br_if $miss
                 local.get $array struct.get $Array $properties ref.is_null i32.eqz br_if $miss
                 local.get $array struct.get $Array $own_prototype
                 (block $proto (param anyref) (result (ref $Object))
                   br_on_cast $proto anyref (ref $Object) drop br $miss)
                 local.tee $holder struct.get $Object $value ref.is_null i32.eqz br_if $miss
                 local.get $holder br $held)
               global.get $fs_lookup_cache_enabled i32.eqz br_if $miss
               local.get $name i32.const 0 i32.le_s br_if $miss
               local.get $name local.get $site return_call $fs_read_function_at)
             local.set $object {dictionary})
           local.set $holder {slot})",
        dictionary = own_dictionary("i32.load"), slot = data_slot(),
        string_length = length_case("local.get $target return_call $fs_primitive_string_length"),
        array_length = length_case("local.get $array struct.get $Array $length local.get $array struct.get $Array $sparse_tail i32.add f64.convert_i32_u return_call $new_number"),
        array_dictionary = own_dictionary("i32.load16_u offset=28"),
    ))));
    for op in tail("$fs_read_named_property_miss") {
        f.add_instruction(op);
    }
    f
}

// A watched prototype holder (fs_record_read_layout: the anchor's identity
// in word 26 above the receiver word, and epoch:25 | second link:1 | slot:6
// in word 28) holds for any compact receiver that lacks `name`. The recorded
// receiver shape proves that; another shape's immutable key filter can too.
// With `name` None, the caller has already proven it. The anchor identity is
// tested first: a polymorphic site whose receivers have other prototypes
// leaves after three loads. Wide and marked receiver words (61440 and above)
// match only exactly.
pub(super) fn compact_watched_primary(shape_word: &str, name: Option<&str>, stale: &str) -> String {
    let absence = name.map_or(String::new(), |name| format!(
        "local.get $shape struct.get $PropertyShape $filter {} i64.and i64.const 0 i64.ne br_if $proto_miss",
        inline_key_bit(name)));
    format!("(block $proto_miss
      local.get $site i32.load16_s offset=26 local.tee $hint i32.const 0 i32.le_s br_if $proto_miss
      (block $held (result (ref $Object))
        (block $anchor (result (ref $Object))
          local.get $object struct.get $Object $own_prototype
          br_on_cast $anchor anyref (ref $Object) drop br $proto_miss)
        local.tee $holder struct.get $PropertyMap $identity i32.const 536870911 i32.and
        local.get $hint i32.ne br_if $proto_miss
        local.get $site i32.load16_u offset=24 local.tee $key {shape_word} i32.ne
        if
          local.get $key i32.const 61440 i32.ge_u br_if $proto_miss
          {absence}
        end
        local.get $site i32.load offset=28 local.tee $entry i32.const 7 i32.shr_u global.get $fs_watch_epoch i32.ne
        if {stale} end
        local.get $holder local.get $entry i32.const 64 i32.and i32.eqz br_if $held
        struct.get $Object $own_prototype br_on_cast $held anyref (ref $Object) drop br $proto_miss)
      struct.get $PropertyMap $values local.get $entry i32.const 63 i32.and array.get $PropertyValuesArray return)")
}

// The 64-bit key filter bit of `fs_property_key_bit(name)`, inline.
pub(super) fn inline_key_bit(name: &str) -> String {
    format!("i64.const 1 local.get {name} i32.const -1028477387 i32.mul i32.const 26 i32.shr_u i64.extend_i32_u i64.shl")
}

// A watched negative-absence record (fs_read_inherited_fill -> fs_watch_chain:
// mode in 512..1024 at word 20, first prototype identity at word 12, epoch at
// word 16, recorded absent compact shape_word > 0 at word 8, keeping word 24 == 0
// so Tier-2 feedback harvesting continues to recognize NegativeAbsence).
// Any compact shape matching `site[8]` OR whose immutable 64-bit `$filter`
// lacks `name`'s bit proves own absence; matching the watched first prototype
// identity (masked with `FS_MAP_WATCHED | FS_MAP_ID_MASK` = 0x5fff_ffff) at the
// current `$fs_watch_epoch` proves the entire prototype chain lacks `name`.
pub(super) fn compact_negative_absence(
    object: &str,
    shape: &str,
    shape_word: &str,
    name: &str,
    site: &str,
    hint: &str,
    return_value: &str,
) -> String {
    let key_bit = inline_key_bit(name);
    format!(
        "(block $neg_miss
           local.get {site} i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if $neg_miss
           local.get {site} i32.load offset=20 i32.const 512 i32.sub i32.const 512 i32.ge_u br_if $neg_miss
           local.get {site} i32.load offset=8 local.tee {hint} i32.const 0 i32.le_s br_if $neg_miss
           local.get {hint} local.get {shape_word} i32.ne
           if
             local.get {shape} struct.get $PropertyShape $filter
             {key_bit} i64.and i64.const 0 i64.ne br_if $neg_miss
           end
           (block $neg_proto (result (ref $Object))
             local.get {object} struct.get $Object $own_prototype
             br_on_cast $neg_proto anyref (ref $Object) drop br $neg_miss)
           struct.get $PropertyMap $identity i32.const 1610612735 i32.and
           local.get {site} i32.load offset=12 i32.const 1073741824 i32.or
           i32.ne br_if $neg_miss
           {return_value})"
    )
}

// A compact receiver keeps its immutable shape across invalidation. After
// clearing the hints, each secondary still checks the actual holder slot
// or its own epoch and anchor. A dictionary restarts at the receiver. A
// receiver whose own slot the cell records reads it in the caller's `own` test.
pub(super) const PRIMARY_STALE: &str =
    "local.get $site i32.const 0 i32.store offset=24 local.get $site i32.const 0 i32.store offset=8 br $proto_miss";

// The host-independent entry is also used by units whose own and
// method hints have already missed. Preserve the typed receiver and the
// decoded shape across a primary miss in the shared reader.
pub(super) fn compact_primary() -> String {
    compact_watched_primary("local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add", Some("$name"), PRIMARY_STALE)
}

pub(super) fn install_helpers(module: &mut WatModule) {
    if module.get_function("fs_other_read_site").is_none() {
        module.add_function(other_entry(super::length_name(module)));
    }
    if module.get_function("fs_read_prototype_site").is_none() {
        module.add_function(entry("fs_read_prototype_site", "$fs_read_named_property_miss"));
    }
    if module.get_function("fs_read_stale_site").is_none() {
        let mut stale = reader("fs_read_stale_site");
        stale.add_instruction(W::Identifier(crate::allocator::flat_body(
            "local.get $site i32.const 0 i32.store offset=24 local.get $site i32.const 0 i32.store offset=8",
        )));
        for op in tail("$fs_read_named_property_miss") {
            stale.add_instruction(op);
        }
        module.add_function(stale);
    }
}

// Word 8 marks the three secondary data slots; see fs_cache_read_shape.
pub(super) fn probe_compact_pic() -> String {
    let mut body = String::from("(block $pic_miss local.get $record_word i32.const -16 i32.ne br_if $pic_miss");
    for offset in [4, 12, 16] {
        body.push_str(&format!("
           local.get $site i32.load offset={offset} local.tee $slot i32.const 6 i32.shr_u
           local.get $shape_word i32.eq
           if
             local.get $object struct.get $PropertyMap $values local.get $slot i32.const 63 i32.and
             array.get $PropertyValuesArray return
           end"));
    }
    body.push_str("\n)");
    body
}

// Keep the own data hit in the interpreter frame. `pc + 5` addresses the
// same 32-byte cell used by the shared miss and by both native readers.
pub(crate) fn interpreter_read(fallback: &str) -> String {
    let watched = watched_holder("$prop_object", "local.get $count", "local.get $index",
        "local.get $pc i32.const 0 i32.store offset=29
         local.get $pc i32.const 0 i32.store offset=13 br $miss");
    format!("block $property_done block $miss
        (block $plain (result (ref $Object)) local.get $acc br_on_cast $plain anyref (ref $Object) drop br $miss)
        local.tee $prop_object struct.get $Object $key_filter local.tee $count
        i32.const 1 i32.sub i32.const 1073741823 i32.lt_u
        if
          local.get $count local.get $pc i32.load offset=29 i32.eq
          if
            local.get $prop_object struct.get $PropertyMap $values local.get $pc i32.load offset=33
            array.get $PropertyValuesArray local.set $acc br $property_done
          end
        end
        local.get $prop_object struct.get $Object $value
        (block $ordinary (param anyref)
          br_on_null $ordinary
          ref.test (ref $RegExpRecord) i32.eqz br_if $miss)
        local.get $prop_object struct.get $PropertyMap $shape br_on_null $miss
        struct.get $PropertyShape $id i32.const 1 i32.add
        local.get $pc i32.load16_u offset=29 i32.ne br_if $miss
        local.get $pc i32.load16_s offset=31 local.tee $count i32.eqz
        if
          local.get $prop_object struct.get $PropertyMap $values local.get $pc i32.load offset=33
          array.get $PropertyValuesArray local.set $acc br $property_done
        end
        local.get $pc i32.load offset=33 local.set $index
        (block $held (result (ref $Object))
          (block $anchor (result (ref $Object))
            local.get $prop_object struct.get $Object $own_prototype br_on_cast $anchor anyref (ref $Object) drop br $miss)
          {watched})
        struct.get $PropertyMap $values local.get $index i32.const 63 i32.and array.get $PropertyValuesArray
        local.set $acc br $property_done end
        ref.null $Object local.set $prop_object {fallback} end ref.null $Object local.set $prop_object")
}

// A leaf callback can use the caller's register window until it observes
// JavaScript. Only a non-null data hit can complete here. Null, invalidation
// and an accessor all resume the normal call and its named Get instruction.
pub(crate) fn install_interpreter_leaf(module: &mut WatModule) {
    let watched = watched_holder("$holder", "local.get $pc i32.load16_s offset=31", "local.get $plan", "br $miss");
    crate::ecmascript::raw(module, "fs_tier0_peek_inherited",
        &[("$object", T::r#ref("$Object")), ("$pc", T::I32)], Some(T::Anyref),
        &[("$holder", T::r#ref("$Object")), ("$plan", T::I32)],
        &format!("block $miss
          local.get $object struct.get $PropertyMap $shape br_on_null $miss struct.get $PropertyShape $id i32.const 1 i32.add
          local.get $pc i32.load16_u offset=29 i32.ne br_if $miss
          local.get $pc i32.load offset=33 local.set $plan
          (block $held (result (ref $Object))
            (block $anchor (result (ref $Object))
              local.get $object struct.get $Object $own_prototype br_on_cast $anchor anyref (ref $Object) drop br $miss)
            {watched})
          struct.get $PropertyMap $values local.get $plan i32.const 63 i32.and array.get $PropertyValuesArray return
          end ref.null any"));
}

/// Inline the compact-receiver arm at loop calls in independently linked
/// units. The original method reader owns fills and every fallback. All
/// three operands here are literals or Wasm locals already evaluated by JS.
/// Restrict it to a following guarded same-unit call. Collection intrinsics
/// and large argument expressions keep the shared method reader.
pub(crate) fn inline_loop_calls(module: &mut WatModule) {
    fn expand(list: &mut Vec<W>, in_loop: bool, remaining: &mut usize) {
        let mut at = 0;
        while at < list.len() {
            if *remaining == 0 { return; }
            if in_loop && at >= 3 && matches!(&list[at], W::Call(name) if name == super::LOCAL_METHOD)
                && list[at + 1..].iter().take(16).any(|op|
                    matches!(op, W::Block { label, .. } if label == "$fs_target_checked"))
                && let [load @ (W::LocalGet(receiver) | W::LocalTee(receiver)), name, site] = &list[at-3..at]
                && [name, site].iter().all(|op| matches!(op, W::I32Const(_) | W::GlobalGet(_)))
            {
                let save = matches!(load, W::LocalTee(_)).then(|| W::local_set(receiver));
                let target = W::local_get(receiver);
                let site = site.clone();
                let name = name.clone();
                let watched = watched_holder("$fs_method_holder", "local.get $fs_method_anchor",
                    "local.get $fs_method_plan", "br $miss");
                let proof = format!("(block $obj (result (ref $Object)) {target}
                    br_on_cast $obj anyref (ref $Object) drop br $miss)
                    local.tee $fs_method_holder struct.get $Object $value
                    (block $ordinary (param anyref)
                      br_on_null $ordinary
                      ref.test (ref $RegExpRecord) i32.eqz br_if $miss)
                    local.get $fs_method_holder struct.get $PropertyMap $shape br_on_null $miss
                    struct.get $PropertyShape $id i32.const 1 i32.add {site} i32.load16_u offset=24 i32.ne br_if $miss
                    {site} i32.load offset=28 local.set $fs_method_plan
                    (block $held (result (ref $Object)) local.get $fs_method_holder
                        {site} i32.load16_s offset=26 local.tee $fs_method_anchor i32.eqz br_if $held
                        struct.get $Object $own_prototype
                        (block $anchor (param anyref) (result (ref $Object))
                            br_on_cast $anchor anyref (ref $Object) drop br $miss)
                        {watched})
                    struct.get $PropertyMap $values local.get $fs_method_plan i32.const 63 i32.and
                    array.get $PropertyValuesArray local.set $fs_method_value br $fs_method_result");
                let replacement = W::block("$fs_method_result", Default::default(),
                    vec![W::block("$miss", Default::default(),
                        vec![W::Identifier(crate::allocator::flat_body(&proof))]),
                        target, name, site, W::call(super::LOCAL_METHOD), W::local_set("$fs_method_value")]);
                at -= 3;
                let saved = save.is_some();
                list.splice(at..at + 4, save.into_iter().chain([replacement, W::local_get("$fs_method_value")]));
                at += usize::from(saved) + 1;
                *remaining -= 1;
            } else {
                let nested = in_loop || matches!(list[at], W::Loop { .. });
                crate::late_cleanup::for_each_list(&list[at], |body| expand(body, nested, remaining));
            }
            at += 1;
        }
    }
    for f in module.functions_mut() {
        let mut remaining = super::INLINE_LOOP_SITES;
        expand(&mut f.body.borrow_mut(), false, &mut remaining);
        if remaining < super::INLINE_LOOP_SITES {
            f.add_local_exact("$fs_method_holder", T::r#ref("$Object"));
            f.add_local_exact("$fs_method_value", T::Anyref);
            f.add_local_exact("$fs_method_anchor", T::I32);
            f.add_local_exact("$fs_method_plan", T::I32);
        }
    }
}
