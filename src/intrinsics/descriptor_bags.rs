//! A linked descriptor factory has immutable key operands and attribute bits.
//! Give up to four of its small literal sites a private shape hint. A warm
//! site needs only the fresh JS objects and their final backing arrays.
use super::*;

const MAX_SITES: usize = 4;

struct Site {
    layout: u32,
    keys: Vec<W>,
}

pub(super) fn localize(module: &mut WatModule) {
    fn visit(list: &mut Vec<W>, sites: &mut Vec<Site>) {
        let mut i = 0;
        while i < list.len() && sites.len() < MAX_SITES {
            if let [
                W::ArrayNewFixed(array, n),
                W::I32Const(layout),
                keys @ ..,
                W::Call(callee),
            ] = list.get(i..i + 9).unwrap_or(&[])
                && array == "$PropertyValuesArray"
                && callee == "$fs_new_descriptor_bag"
                && (2..=6).contains(n)
                && u32::from(*n) == *layout as u32 & 7
                && keys.iter().all(|k| {
                    matches!(k, W::I32Const(_))
                        || matches!(k, W::GlobalGet(g) if g.starts_with("$fs_unit_data_"))
                })
            {
                let call = W::call(format!("$fs_unit_descriptor_bag_{}", sites.len()));
                sites.push(Site {
                    layout: *layout as u32,
                    keys: keys.to_vec(),
                });
                list.splice(i..i + 9, [call]);
            } else {
                crate::late_cleanup::for_each_list(&mut list[i], |nested| visit(nested, sites));
            }
            i += 1;
        }
    }
    let mut sites = Vec::new();
    for f in module.functions_mut() {
        if sites.len() == MAX_SITES {
            break;
        }
        visit(&mut f.body.borrow_mut(), &mut sites);
    }
    for (i, site) in sites.into_iter().enumerate() {
        let shape = format!("$fs_bag_shape_{i}");
        let ty = T::ref_null("$PropertyShape");
        module.globals.insert(
            shape.clone(),
            tarnik_ast::Global {
                name: shape.clone(),
                ty: ty.clone(),
                mutable: true,
                init: vec![W::ref_null(ty)],
            },
        );
        let mut f = WatFunction::new(&format!("fs_unit_descriptor_bag_{i}"));
        let n = site.layout & 7;
        let flags = site.layout >> 11;
        let params: Vec<_> = (0..n).map(|j| format!("$v{j}")).collect();
        for param in &params {
            f.add_param(param, &T::Anyref);
        }
        f.results = vec![T::r#ref("$Object")];
        f.add_local_exact("$bag", T::r#ref("$Object"));
        f.add_local_exact("$layout", T::r#ref("$PropertyShape"));
        f.add_local_exact("$root", T::Anyref);
        f.add_local_exact("$entries", T::r#ref("$PropertyEntriesArray"));
        f.add_local_exact("$values", T::r#ref("$PropertyValuesArray"));
        let mut hot = format!("block $cold global.get {shape} br_on_null $cold local.set $layout
            global.get $global_object_prototype local.set $root global.get $fs_empty_property_entries local.set $entries ");
        for (bit, local, cache) in [
            (false, "$fixed", "$fs_value_descriptor_shape"),
            (true, "$config", "$fs_config_descriptor_shape"),
        ] {
            if (0..n).any(|j| (flags & (1 << j) != 0) == bit) {
                f.add_local_exact(local, T::r#ref("$PropertyShape"));
                hot += &format!("global.get {cache} br_on_null $cold local.set {local} ");
            }
        }
        for (j, param) in params.iter().enumerate() {
            let (size, layout, config) = if flags & (1 << j) != 0 {
                (2, "$config", "i32.const 1 ref.i31")
            } else {
                (1, "$fixed", "")
            };
            hot += &format!("i32.const 0 local.get $entries i32.const {size} ref.null any i32.const 0 local.get {layout}
                local.get {param} {config} array.new_fixed $PropertyValuesArray {size} local.get $root ref.null any struct.new $Object ");
        }
        hot += &format!(
            "array.new_fixed $PropertyValuesArray {n} local.set $values
            i32.const 0 local.get $entries i32.const {n} ref.null any i32.const 0 local.get $layout
            local.get $values local.get $root ref.null any struct.new $Object return end"
        );
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&hot)));
        f.add_instructions(params.iter().map(W::local_get).collect());
        f.add_instruction(W::ArrayNewFixed("$PropertyValuesArray".into(), n as u16));
        f.add_instruction(W::i32_const(site.layout as i32));
        f.add_instructions(site.keys);
        f.add_instructions(vec![
            W::call("$fs_new_descriptor_bag"),
            W::local_tee("$bag"),
            W::struct_get("$Object", "$shape"),
            W::global_set(shape),
            W::local_get("$bag"),
        ]);
        module.add_function(f);
    }
}
