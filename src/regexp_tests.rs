//! Each plan is valid for one receiver and one matcher. A miss takes the
//! ordinary method path. Never root a user-supplied RegExp, its lastIndex
//! or an arbitrary method on the prototype.
use tarnik_ast::{Global, StructField, WasmType as T, WatFunction, WatInstruction as W, WatModule};

pub(super) const PLAN: &str = "$RegExpTestPlan";
// A whole image shares one budget across the application and all of its
// dependencies. Keep separately loaded units on the smaller per-unit budget.
const WHOLE_SITES: usize = 32;
const LINKED_SITES: usize = 16;
const RESULT: &str = "$fs_regex_outcome";

fn fields() -> [(&'static str, T); 9] {
    [
        ("$id", T::I32),
        ("$epoch", T::I32),
        ("$record", T::ref_null("$RegExpRecord")),
        ("$proto", T::ref_null("$Object")),
        ("$exec", T::ref_null("$Function")),
        ("$low", T::I64),
        ("$high", T::I64),
        ("$wide", T::I32),
        ("$negative", T::ref_null("$I64Array")),
    ]
}

fn site_name(index: usize) -> String {
    format!("$fs_test_plan_{index}")
}

fn define(module: &mut WatModule) {
    module.add_type(
        PLAN,
        T::Struct(
            fields()
                .into_iter()
                .map(|(name, ty)| StructField {
                    name: Some(name.into()),
                    ty,
                    mutable: true,
                })
                .collect(),
        ),
    );
    let linked = module.is_frozen("new_number") || module.unit_table_base.is_some();
    if linked {
        // The names table is sorted by address. Only an exact published
        // (start, length) pair is guaranteed to outlive its starting unit.
        crate::ecmascript::raw(
            module, "fs_test_permanent",
            &[("$lit", T::r#ref("$StaticString"))], Some(T::I32),
            &[("$p", T::I32), ("$table", T::I32), ("$low", T::I32),
              ("$high", T::I32), ("$mid", T::I32), ("$at", T::I32)],
            "local.get $lit struct.get $StaticString $offset local.tee $p
             global.get $data_offsets_offset i32.lt_u if i32.const 1 return end
             global.get $fs_unit_names local.tee $table i32.eqz if i32.const 0 return end
             local.get $table i32.load local.set $high
             block $done loop $search
               local.get $low local.get $high i32.ge_u br_if $done
               local.get $low local.get $high i32.add i32.const 1 i32.shr_u local.tee $mid
               i32.const 3 i32.shl local.get $table i32.add local.tee $at i32.load offset=4
               local.get $p i32.eq
               if local.get $at i32.load offset=8 local.get $lit struct.get $StaticString $length i32.eq return end
               local.get $at i32.load offset=4 local.get $p i32.lt_u
               if local.get $mid i32.const 1 i32.add local.set $low
               else local.get $mid local.set $high end
               br $search
             end end i32.const 0",
        );
    }
    let permanent = if linked {
        "call $fs_test_permanent i32.eqz br_if $done"
    } else {
        "struct.get $StaticString $offset global.get $data_offsets_offset i32.ge_u br_if $done"
    };
    // The original method guard has already checked the shape, keys, flags,
    // record class, and live test and exec values. Bind only a static pattern
    // from the main realm. An old plan can regain its stamp after an unrelated
    // structural mutation. Its matcher and negative table stay paired.
    let realm = if module.globals.contains_key("$fs_realm_count") {
        "global.get $fs_realm_count br_if $done"
    } else {
        ""
    };
    crate::ecmascript::raw(
        module, "fs_test_plan_bind",
        &[("$plan", T::r#ref(PLAN)), ("$object", T::r#ref("$Object")),
          ("$proto", T::r#ref("$Object")), ("$record", T::r#ref("$RegExpRecord")),
          ("$words", T::r#ref("$I32Array")), ("$text", T::Anyref)],
        None, &[("$id", T::I32)],
        &format!(
            "block $done
               {realm}
               global.get $fs_watch_epoch i32.const 0 i32.le_s br_if $done
               local.get $plan struct.get $RegExpTestPlan $id
               if
                 local.get $object struct.get $Object $identity i32.const 536870911 i32.and
                 local.get $plan struct.get $RegExpTestPlan $id i32.ne br_if $done
                 local.get $record local.get $plan struct.get $RegExpTestPlan $record ref.eq i32.eqz br_if $done
                 local.get $proto local.get $plan struct.get $RegExpTestPlan $proto ref.eq i32.eqz br_if $done
               else
                 local.get $record struct.get $RegExpRecord $source ref.test (ref $StaticString) i32.eqz br_if $done
                 local.get $record struct.get $RegExpRecord $flags ref.test (ref $StaticString) i32.eqz br_if $done
                 local.get $record struct.get $RegExpRecord $source ref.cast (ref $StaticString)
                 {permanent}
                 local.get $record struct.get $RegExpRecord $flags ref.cast (ref $StaticString)
                 struct.get $StaticString $length
                 if
                   local.get $record struct.get $RegExpRecord $flags ref.cast (ref $StaticString)
                   {permanent}
                 end
                 local.get $object call $fs_watch_map local.tee $id i32.eqz br_if $done
                 local.get $proto call $fs_watch_map i32.eqz br_if $done
                 local.get $plan local.get $id struct.set $RegExpTestPlan $id
                 local.get $plan local.get $record struct.set $RegExpTestPlan $record
                 local.get $plan local.get $proto struct.set $RegExpTestPlan $proto
                 local.get $plan local.get $proto struct.get $PropertyMap $values
                 i32.const 1 array.get $PropertyValuesArray ref.cast (ref $Function) struct.set $RegExpTestPlan $exec
                 local.get $plan local.get $words i32.const 0 array.get $I32Array i64.extend_i32_u
                 local.get $words i32.const 1 array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or
                 struct.set $RegExpTestPlan $low
                 local.get $plan local.get $words i32.const 2 array.get $I32Array i64.extend_i32_u
                 local.get $words i32.const 3 array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or
                 struct.set $RegExpTestPlan $high
                 local.get $plan local.get $words array.len i32.const 5 i32.eq struct.set $RegExpTestPlan $wide
               end
               local.get $plan global.get $fs_watch_epoch struct.set $RegExpTestPlan $epoch
               local.get $plan struct.get $RegExpTestPlan $negative ref.is_null
               local.get $text ref.test (ref $StaticString) i32.and
               if local.get $plan i32.const 64 array.new_default $I64Array struct.set $RegExpTestPlan $negative end
             end"
        ),
    );
    // Eval can reuse addresses after the last live string dies. Cache
    // whole-program data and published names only. Linked units check
    // membership on insertion, never on a hit.
    // Zero is an uninitialized stamp. The runtime starts at 1 and disables
    // watches permanently at -1. Only a positive epoch can enter a plan.
    // Probe has no allocations, JS calls or observable writes. Return -1 on a
    // miss. The epoch protects structure, not overwrites. Always check the
    // current record (including compile()), lastIndex, exec, and test.
    crate::ecmascript::raw(
        module, "fs_test_plan_probe",
        &[("$this", T::Anyref), ("$text", T::Anyref), ("$plan", T::r#ref(PLAN))],
        Some(T::I32),
        &[("$object", T::r#ref("$Object")), ("$values", T::r#ref("$PropertyValuesArray")),
          ("$str", T::r#ref("$String")), ("$bytes", T::r#ref("$StringBytes")),
          ("$lit", T::r#ref("$StaticString")), ("$p", T::I32), ("$end", T::I32),
          ("$c", T::I32), ("$lo", T::I64), ("$hi", T::I64),
          ("$cache", T::r#ref("$I64Array")), ("$slot", T::I32), ("$key", T::I64)],
        &format!(
            "block $slow
               local.get $plan struct.get $RegExpTestPlan $epoch global.get $fs_watch_epoch i32.ne br_if $slow
               (block $receiver (result (ref $Object))
                 local.get $this br_on_cast $receiver anyref (ref $Object) drop br $slow)
               local.tee $object struct.get $Object $identity i32.const 536870911 i32.and
               local.get $plan struct.get $RegExpTestPlan $id i32.ne br_if $slow
               (block $record (result (ref $RegExpRecord))
                 local.get $object struct.get $Object $value
                 br_on_cast $record anyref (ref $RegExpRecord) drop br $slow)
               local.get $plan struct.get $RegExpTestPlan $record ref.eq i32.eqz br_if $slow
               local.get $object struct.get $PropertyMap $values i32.const 0 array.get $PropertyValuesArray
               ref.test (ref $Number) i32.eqz br_if $slow
               local.get $plan struct.get $RegExpTestPlan $proto ref.as_non_null
               struct.get $PropertyMap $values local.set $values
               (block $exec (result (ref $Function))
                 local.get $values i32.const 1 array.get $PropertyValuesArray
                 br_on_cast $exec anyref (ref $Function) drop br $slow)
               local.get $plan struct.get $RegExpTestPlan $exec ref.eq i32.eqz br_if $slow
               (block $method (result (ref $Function))
                 local.get $values i32.const 2 array.get $PropertyValuesArray
                 br_on_cast $method anyref (ref $Function) drop br $slow)
               struct.get $Function $func global.get $fs_test_builtin_code i32.ne br_if $slow
               (block $literal (result (ref $StaticString))
                 (block $flat (result (ref $String))
                   local.get $text br_on_cast $flat anyref (ref $String)
                   br_on_cast $literal anyref (ref $StaticString) drop br $slow)
                 local.set $str
                 (block $data (result (ref $StringBytes))
                   local.get $str struct.get $String $data
                   br_on_cast $data anyref (ref $StringBytes) drop br $slow)
                 local.set $bytes
                 local.get $str struct.get $String $info i32.const 536870911 i32.and local.tee $p
                 local.get $str struct.get $String $length i32.add local.set $end
                 {flat})
               local.set $lit
               local.get $lit struct.get $StaticString $offset local.set $p
               {eligible}
               local.get $p local.get $lit struct.get $StaticString $length i32.const 1 i32.shl i32.add local.set $end
               local.get $plan struct.get $RegExpTestPlan $negative br_on_null $slow local.set $cache
               local.get $p i32.const 2 i32.shr_u local.get $end i32.xor i32.const 63 i32.and local.set $slot
               local.get $p i64.extend_i32_u i64.const 32 i64.shl local.get $end i64.extend_i32_u i64.or local.set $key
               local.get $cache local.get $slot array.get $I64Array local.get $key i64.eq
               if i32.const 0 return end
               {literal}
             end
             i32.const -1",
             eligible = if linked { "" } else { "local.get $p global.get $data_offsets_offset i32.ge_u br_if $slow" },
             flat = scan(false, linked), literal = scan(true, linked),
        ),
    );
}

fn scan(literal: bool, linked: bool) -> String {
    // A 4-word bitmap with a zero upper half cannot match a unit >= 64.
    // Keep that common narrow-string loop free of variable shifts for the
    // remaining units. Only complete negative scans populate the static table.
    let narrow = if literal {
        ""
    } else {
        "local.get $hi i64.eqz local.get $plan struct.get $RegExpTestPlan $wide i32.eqz i32.and
         if
           block $done_low loop $scan_low
             local.get $p local.get $end i32.ge_u br_if $done_low
             local.get $bytes local.get $p array.get_u $StringBytes local.tee $c i32.const 64 i32.lt_u
             if
               local.get $lo local.get $c i64.extend_i32_u i64.shr_u i32.wrap_i64 i32.const 1 i32.and
               if i32.const 1 return end
             end
             local.get $p i32.const 1 i32.add local.set $p br $scan_low
           end end
           i32.const 0 return
         end"
    };
    let (read, step, cache) = if literal {
        (
            "local.get $p i32.load16_u",
            2,
            if linked {
                "local.get $lit call $fs_test_permanent if local.get $cache local.get $slot local.get $key array.set $I64Array end"
            } else {
                "local.get $cache local.get $slot local.get $key array.set $I64Array"
            },
        )
    } else {
        (
            "local.get $bytes local.get $p array.get_u $StringBytes",
            1,
            "",
        )
    };
    format!(
        "local.get $plan struct.get $RegExpTestPlan $low local.set $lo
         local.get $plan struct.get $RegExpTestPlan $high local.set $hi
         {narrow}
         block $none loop $again
           local.get $p local.get $end i32.ge_u br_if $none
           {read} local.tee $c i32.const 128 i32.lt_u
           if
             local.get $hi local.get $lo local.get $c i32.const 64 i32.ge_u select
             local.get $c i64.extend_i32_u i64.shr_u i32.wrap_i64 i32.const 1 i32.and
             if i32.const 1 return end
           else
             local.get $plan struct.get $RegExpTestPlan $wide br_if $slow
           end
           local.get $p i32.const {step} i32.add local.set $p br $again
         end end
         {cache} i32.const 0 return"
    )
}

pub(crate) struct Sites {
    limit: usize,
    count: usize,
    prefixes: std::collections::BTreeMap<String, Prefix>,
}

impl Sites {
    pub(crate) fn new(module: &WatModule) -> Option<Self> {
        let linked = module.is_frozen("new_number") || module.unit_table_base.is_some();
        if !module.globals.contains_key("$fs_test_builtin_code")
            || module.get_function("fs_test_method").is_none()
            || (linked && !module.globals.contains_key("$fs_unit_names"))
            || module.get_function("fs_watch_map").is_none()
            || !module.globals.contains_key("$fs_watch_epoch")
            || !module.globals.contains_key("$data_offsets_offset")
        {
            return None;
        }
        Some(Self {
            limit: if linked { LINKED_SITES } else { WHOLE_SITES },
            count: 0,
            prefixes: Default::default(),
        })
    }

    pub(crate) fn rewrite(&mut self, function: &mut WatFunction) -> usize {
        let before = self.count;
        self.branches(&mut function.body.borrow_mut());
        if before != self.count {
            function.add_local_exact(RESULT, T::I32);
            if let Some(prefix) = early_return(function) {
                self.prefixes.insert(format!("${}", function.name), prefix);
            }
        }
        self.count - before
    }

    fn branches(&mut self, list: &mut Vec<W>) {
        const DONE: &str = "$fs_regex_tested";
        let mut pos = 0;
        while self.count < self.limit && pos < list.len() {
            crate::late_cleanup::for_each_list(&list[pos], |child| self.branches(child));
            if !matches!(&list[pos], W::Call(name) if name == "$fs_test_method") || pos < 5 {
                pos += 1;
                continue;
            }
            let [
                W::LocalTee(recv),
                name @ (W::I32Const(_) | W::GlobalGet(_)),
                site @ (W::I32Const(_) | W::GlobalGet(_)),
                W::LocalGet(value),
                W::LocalTee(arg),
            ] = &list[pos - 5..pos]
            else {
                pos += 1;
                continue;
            };
            let mut after = pos + 1;
            if matches!(&list[after..], [W::I32Const(tag), W::Drop, ..]
                if tag & !jawsm::SITE_RESET == jawsm::SITE_MARKER)
            {
                after += 2;
            }
            let (end, invert) = match &list[after..] {
                [W::Call(f), ..]
                    if matches!(
                        f.as_str(),
                        "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool"
                    ) =>
                {
                    (after + 1, false)
                }
                [W::I32Const(0), W::Call(f), ..]
                    if matches!(f.as_str(), "$fs_is_immediate" | "$fs_local_fs_is_immediate") =>
                {
                    (after + 2, true)
                }
                _ => {
                    pos += 1;
                    continue;
                }
            };
            let plan = site_name(self.count);
            self.count += 1;
            let mut probe = vec![
                W::LocalGet(recv.clone()),
                W::LocalGet(value.clone()),
                W::LocalTee(arg.clone()),
                W::global_get(&plan),
                W::call("$fs_test_plan_probe"),
                W::local_tee(RESULT),
                W::I32Const(0),
                W::I32GeS,
                W::br_if(DONE),
                W::LocalGet(recv.clone()),
                name.clone(),
                site.clone(),
                W::LocalGet(arg.clone()),
                W::global_get(&plan),
            ];
            // A replacement method can return any JS value. Preserve its
            // original comparison (including === false), and source marker.
            probe.push(W::call("$fs_test_plan_miss"));
            probe.extend_from_slice(&list[pos + 1..end]);
            if invert {
                probe.push(W::I32Eqz);
            }
            probe.push(W::local_set(RESULT));
            let mut replacement = vec![
                W::LocalSet(recv.clone()),
                W::block(DONE, Default::default(), probe),
                W::local_get(RESULT),
            ];
            if invert {
                replacement.push(W::I32Eqz);
            }
            let start = pos - 5;
            pos = start + replacement.len();
            list.splice(start..end, replacement);
        }
    }

    pub(crate) fn install(mut self, module: &mut WatModule) {
        if self.count == 0 {
            return;
        }
        define(module);
        super::define_regexp_method(module, true);
        self.prefixes
            .retain(|_, prefix| module.globals.contains_key(prefix.binding.as_str()));
        if !self.prefixes.is_empty() && module.globals.contains_key("$fs_call_budget") {
            // Limit call-site growth independently of the number of plans.
            let mut budget = 24;
            for function in module.functions_mut() {
                if function.name.starts_with("fs_scalar_body_") {
                    inline_returns(&mut function.body.borrow_mut(), &self.prefixes, &mut budget);
                }
            }
        }
        for i in 0..self.count {
            let name = site_name(i);
            let mut init: Vec<_> = fields()
                .into_iter()
                .map(|(_, ty)| match ty {
                    T::I32 => W::I32Const(0),
                    T::I64 => W::I64Const(0),
                    other => W::ref_null(other),
                })
                .collect();
            init.push(W::StructNew(PLAN.into()));
            module.globals.insert(
                name.as_str().into(),
                Global {
                    name: name.as_str().into(),
                    ty: T::r#ref(PLAN),
                    mutable: false,
                    init,
                },
            );
        }
    }
}

// A pure branch can return its input without entering the scalar body. The
// optional left operand of || may test the primitive string's length. If the
// right operand alone proves the branch true, reading that length and
// comparing it strictly cannot change the result or run user code.
#[derive(Clone)]
struct Prefix {
    binding: String,
    plan: tarnik_ast::Name,
    positive: bool,
}

fn early_return(function: &WatFunction) -> Option<Prefix> {
    if !function.name.starts_with("fs_scalar_body_") {
        return None;
    }
    let body = function.body.borrow();
    let [
        W::LocalGet(scope),
        W::LocalSet(alias),
        W::LocalGet(input),
        W::LocalSet(x),
        rest @ ..,
    ] = body.as_slice()
    else {
        return None;
    };
    if alias == input
        || alias == x
        || function.params.first()?.0.as_ref()? != scope
        || function.params.get(2)?.0.as_ref()? != input
    {
        return None;
    }

    let returns_x = |then: &[W]| {
        matches!(then,
        [W::LocalGet(result), W::Return, ..] if result == x)
    };
    let condition = |code: &[W]| {
        let [
            W::LocalGet(s),
            W::I32Const(_) | W::GlobalGet(_),
            W::I32Const(_) | W::GlobalGet(_),
            W::Call(read),
            W::LocalSet(recv),
            W::Block {
                label,
                instructions,
                ..
            },
            W::LocalGet(value),
            tail @ ..,
        ] = code
        else {
            return None;
        };
        if s != alias
            || !read.starts_with(crate::module_sites::CONSTANT_PREFIX)
            || label != "$fs_regex_tested"
            || value != RESULT
            || recv == x
        {
            return None;
        }
        let test = instructions.borrow();
        let [
            W::LocalGet(r),
            W::LocalGet(arg),
            W::LocalTee(tmp),
            W::GlobalGet(plan),
            W::Call(probe),
            ..,
        ] = test.as_slice()
        else {
            return None;
        };
        if r != recv || arg != x || tmp == x || probe != "$fs_test_plan_probe" {
            return None;
        }
        let positive = match tail {
            [] => true,
            [W::I32Eqz] => false,
            _ => return None,
        };
        Some(Prefix {
            binding: format!("{read}_value"),
            plan: plan.clone(),
            positive,
        })
    };
    let after_length = match rest {
        [
            W::GlobalGet(_),
            W::LocalGet(subject),
            W::I32Const(_),
            W::I32Const(_) | W::GlobalGet(_),
            W::Call(len),
            W::Call(eq),
            tail @ ..,
        ]
        | [
            W::LocalGet(subject),
            W::I32Const(_),
            W::I32Const(_) | W::GlobalGet(_),
            W::Call(len),
            W::GlobalGet(_),
            W::Call(eq),
            tail @ ..,
        ] if subject == x
            && matches!(
                len.as_str(),
                crate::lookups::LENGTH_READ_AT | "$fs_unit_length_read_at"
            )
            && matches!(
                eq.as_str(),
                "$fs_branch_strict_equal" | "$fs_branch_fs_local_strict_equal"
            ) =>
        {
            Some(tail)
        }
        [
            W::LocalGet(subject),
            W::I32Const(_),
            W::I32Const(_) | W::GlobalGet(_),
            W::Call(len),
            W::F64Const(_),
            W::Call(eq),
            W::I31GetU,
            tail @ ..,
        ] if subject == x
            && len == crate::lookups::LENGTH_SPLIT_AT
            && eq == "$fs_pair_strict_equal_en_value" =>
        {
            Some(tail)
        }
        [
            W::LocalGet(subject),
            W::I32Const(_),
            W::I32Const(_) | W::GlobalGet(_),
            W::Call(len),
            W::F64Const(_),
            W::Call(eq),
            tail @ ..,
        ] if subject == x
            && len == "$fs_unit_length_split_at"
            && eq == "$fs_branch_fs_local_fs_pair_strict_equal_en_value" =>
        {
            Some(tail)
        }
        _ => None,
    };
    if let Some(tail) = after_length {
        let [
            W::LocalTee(result),
            W::I32Eqz,
            W::If {
                then: right,
                r#else: None,
            },
            W::LocalGet(read),
            W::If { then, r#else: None },
            ..,
        ] = tail
        else {
            return None;
        };
        if read != result || !returns_x(&then.borrow()) {
            return None;
        }
        let right = right.borrow();
        let [test @ .., W::LocalSet(save)] = right.as_slice() else {
            return None;
        };
        if save != result {
            return None;
        }
        return condition(test);
    }
    let end = rest
        .iter()
        .take(10)
        .position(|w| matches!(w, W::If { .. }))?;
    let W::If { then, r#else: None } = &rest[end] else {
        return None;
    };
    if !returns_x(&then.borrow()) {
        return None;
    }
    condition(&rest[..end])
}

fn inline_returns(
    list: &mut Vec<W>,
    prefixes: &std::collections::BTreeMap<String, Prefix>,
    budget: &mut usize,
) {
    use crate::call_protocol::{DIRECT_CALLEE, DIRECT_RESULT};
    const MISS: &str = "$fs_test_regular_call";
    const DONE: &str = "$fs_test_result";
    let mut pos = 0;
    while pos < list.len() && *budget != 0 {
        crate::late_cleanup::for_each_list(&list[pos], |child| {
            inline_returns(child, prefixes, budget)
        });
        let [
            W::LocalGet(callee),
            W::StructGet(ty, field),
            W::RefNull(T::Anyref),
            W::LocalGet(x),
            W::RefNull(T::Anyref),
            W::RefNull(T::Anyref),
            W::RefNull(T::Anyref),
            W::I32Const(1),
            W::RefNull(T::Anyref),
            W::Call(target),
            W::LocalSet(result),
            ..,
        ] = &list[pos..]
        else {
            pos += 1;
            continue;
        };
        let Some(prefix) = prefixes.get(target.as_str()) else {
            pos += 1;
            continue;
        };
        if callee != DIRECT_CALLEE
            || result != DIRECT_RESULT
            || ty != "$Function"
            || field != "$scope"
        {
            pos += 1;
            continue;
        }
        // This is inside the guarded direct-call arm. No operand can throw
        // or invoke JS. A miss (including the depth limit) keeps the call.
        let mut guard = vec![
            W::global_get("$fs_call_budget"),
            W::I32Const(0),
            W::I32LeS,
            W::br_if(MISS),
            W::global_get(&prefix.binding),
            W::LocalGet(x.clone()),
            W::GlobalGet(prefix.plan.clone()),
            W::call("$fs_test_plan_probe"),
        ];
        if prefix.positive {
            guard.extend([W::I32Const(1), W::I32Ne]);
        }
        guard.extend([
            W::br_if(MISS),
            W::LocalGet(x.clone()),
            W::local_set(DIRECT_RESULT),
            W::br(DONE),
        ]);
        let mut code = vec![W::block(MISS, Default::default(), guard)];
        code.extend_from_slice(&list[pos..pos + 11]);
        list.splice(pos..pos + 11, [W::block(DONE, Default::default(), code)]);
        *budget -= 1;
        pos += 1;
    }
}
