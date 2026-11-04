//! Compatible local transforms, one function at a time. Global selection and
//! installation remain ordered barriers; saved sites avoid a second body walk.
use std::collections::{BTreeMap, BTreeSet};
use anyhow::Result;
use tarnik_ast::{Global, InstructionsListWrapped, WatInstruction as W, WasmType as T, WatModule};

struct Declaration { list: InstructionsListWrapped, at: usize, pair: (i32, i32) }
#[derive(Default)]
pub(crate) struct Stats { pub constructors: usize, pub updates: usize, pub empty: usize, pub declarations: usize }

pub(crate) fn run(module: &mut WatModule, empty: bool, bindings: bool) -> Result<Stats> {
    crate::numeric_helpers::validate(module)?;
    if empty { crate::empty_arguments::validate(module)?; }
    let constants = if bindings { crate::scope_storage::constants(module) } else { BTreeMap::new() };
    let mut stats = Stats::default();
    let mut sites = Vec::new();
    for key in module.function_keys() {
        let function = module.get_function_by_key_unchecked(key);
        let body = function.body.clone();
        let next = function.locals_counters.get(tarnik_ast::NameText::new("$fs_numeric_update")).copied().unwrap_or(0) + 1;
        let mut temp = None;
        rewrite(module, &body, empty, bindings, &constants, next, &mut temp, &mut sites, &mut stats);
        if let Some(expected) = temp {
            let actual = module.get_function_by_key_unchecked_mut(key).add_local("$fs_numeric_update", T::Anyref);
            assert_eq!(actual, expected);
        }
    }
    if stats.empty != 0 {
        module.globals.insert("$fs_empty_arguments".into(), Global { name: "$fs_empty_arguments".into(),
            ty: T::r#ref("$JSArgs"), mutable: false, init: vec![W::ArrayNewFixed("$JSArgs".into(), 0)] });
    }
    // Selection is sorted exactly like the original module-wide pass. Only
    // immutable binding metadata is pooled; operand evaluation stays in place.
    let pairs: BTreeSet<_> = sites.iter().map(|site|site.pair).collect();
    let references: BTreeMap<_, _> = pairs.into_iter().map(|pair| {
        (pair, crate::scope_storage::reference(module, pair.0, pair.1))
    }).collect();
    let mut lists = BTreeMap::<usize, (InstructionsListWrapped, Vec<(usize, (i32, i32))>)>::new();
    for site in sites {
        lists.entry(std::rc::Rc::as_ptr(&site.list) as usize)
            .or_insert_with(|| (site.list.clone(), Vec::new())).1.push((site.at, site.pair));
    }
    for (_, (list, sites)) in lists {
        let input = std::mem::take(&mut *list.borrow_mut());
        let mut output = Vec::with_capacity(input.len() + sites.len());
        let mut sites = sites.into_iter().peekable();
        for (at, instruction) in input.into_iter().enumerate() {
            if sites.peek().is_some_and(|site|site.0 == at) {
                let (_, pair) = sites.next().unwrap();
                output.extend(references[&pair].iter().cloned());
                output.push(W::call("$fs_declare_binding"));
                stats.declarations += 1;
            } else { output.push(instruction); }
        }
        assert!(sites.next().is_none(), "stale declaration location");
        *list.borrow_mut() = output;
    }
    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
fn rewrite(module: &WatModule, list: &InstructionsListWrapped, empty: bool, bindings: bool,
    constants: &BTreeMap<String, i32>, next: u32, temp: &mut Option<String>,
    sites: &mut Vec<Declaration>, stats: &mut Stats)
{
    tarnik_ast::rewrite::rewrite_list(module, list, &mut |out, instruction| {
        if let W::Call(name) = &instruction {
            if name == "$new_number" {
                stats.constructors += 1;
                return Some(W::StructNew("$Number".into()));
            }
            if name == "$increment_number" || name == "$decrement_number" {
                let temp = temp.get_or_insert_with(|| format!("$fs_numeric_update-{next}"));
                out.extend([
                    W::local_tee(&*temp), W::ref_test(T::r#ref("$Number")),
                    W::r#if(vec![W::local_get(&*temp), W::ref_cast(T::r#ref("$Number")),
                        W::struct_get("$Number", "$value"), W::F64Const(1.),
                        if name == "$increment_number" { W::F64Add } else { W::F64Sub },
                        W::StructNew("$Number".into()), W::local_set(&*temp)],
                        Some(vec![W::local_get(&*temp), instruction.clone(), W::local_set(&*temp)])),
                    W::local_get(&*temp),
                ]);
                stats.updates += 1;
                return None;
            }
            if bindings && name == "$declare_variable" {
                let args = out.argument_slices(&instruction);
                let value = |arg: &[W]| match arg {
                    [W::I32Const(value)] => Some(*value),
                    [W::GlobalGet(name)] => constants.get(name.as_str()).copied(),
                    _ => None,
                };
                if let (Some(key), Some(flags)) = (args.get(1).and_then(|arg|value(arg)), args.get(3).and_then(|arg|value(arg))) {
                    sites.push(Declaration { list: list.clone(), at: out.output().len(), pair: (key, flags) });
                }
            }
        }
        if empty {
            let count = match &instruction {
                W::ArrayNewFixed(name, 0) if name == "$JSArgs" => Some(0),
                W::ArrayNew(name) if name == "$JSArgs" && matches!(out.output(), [.., W::RefNull(T::Anyref), W::I32Const(0)]) => Some(2),
                _ => None,
            };
            if let Some(count) = count {
                out.replace_tail(count, [W::global_get("$fs_empty_arguments")]);
                stats.empty += 1;
                return None;
            }
        }
        // Inserted numeric slow paths contain the original helper call. Visit
        // only original children so that call cannot expand itself recursively.
        crate::instruction_facts::children(&instruction, |child| rewrite(module, child, empty, bindings, constants, next, temp, sites, stats));
        Some(instruction)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::{WatFunction, TypeDefinition, Signature};
    fn fixture() -> WatModule {
        let mut module = WatModule::new();
        module.types.push(TypeDefinition::Type("$JSArgs".into(), T::Array {mutable:true, ty:Box::new(T::Anyref)}));
        let mut new = WatFunction::new("new_number"); new.add_param("$number", &T::F64);
        new.add_result(T::Anyref);
        new.set_body(vec![W::local_get("$number"), W::StructNew("$Number".into()), W::Return]);
        module.add_function(new);
        let mut declaration = WatFunction::new("declare_variable");
        for (name, ty) in [("$scope",T::Anyref),("$name",T::I32),("$value",T::Anyref),("$flags",T::I32)] { declaration.add_param(name,&ty); }
        declaration.add_result(T::Anyref); module.add_function(declaration);
        for helper in ["increment_number", "decrement_number"] {
            let mut function = WatFunction::new(helper); function.add_param("$value",&T::Anyref); function.add_result(T::Anyref); module.add_function(function);
        }
        module.globals.insert("$key".into(), Global {name:"$key".into(),ty:T::I32,mutable:false,init:vec![W::I32Const(88)]});
        let mut function = WatFunction::new("test");
        function.add_local("$fs_numeric_update",T::Anyref);
        let mut body = Vec::new();
        for index in 0..64 {
            body.extend([W::F64Const(3.), W::call("$new_number"), W::call("$increment_number"), W::Drop,
                W::ref_null_any(), W::I32Const(0), W::ArrayNew("$JSArgs".into()), W::Drop,
                W::ArrayNewFixed("$JSArgs".into(),0), W::Drop,
                W::ref_null_any(), if index%2==0 {W::I32Const(index)} else {W::global_get("$key")}, W::ref_null_any(), W::I32Const(4), W::call("$declare_variable"), W::Drop]);
        }
        function.set_body(vec![W::block("$outer",Signature::default(),body.clone()),
            W::r#try(body,vec![("$JSException".into(),vec![W::Drop])],None)]);
        module.add_function(function); module
    }
    #[test]
    fn fused_pipeline_matches_ordered_transforms_and_keeps_operand_evaluation() {
        for empty in [false,true] { for bindings in [false,true] {
            let mut expected=fixture();
            crate::numeric_helpers::inline(&mut expected).unwrap();
            if empty {crate::empty_arguments::share(&mut expected).unwrap();}
            if bindings {crate::scope_storage::pool_declarations(&mut expected).unwrap();}
            let mut actual=fixture();
            let stats=run(&mut actual,empty,bindings).unwrap();
            assert_eq!(actual.to_string(),expected.to_string());
            assert_eq!(stats.updates,128); assert_eq!(stats.empty,if empty {256}else{0});
            assert_eq!(stats.declarations,if bindings {128}else{0});
        }}
    }
}
