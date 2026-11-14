//! Controlled unused runtime growth, applied after compiler passes.
use tarnik_ast::{Global, Nullable, StructField, WasmType as T, WatFunction, WatInstruction as W, WatModule};
fn number(key:&str)->usize { std::env::var(key).ok().and_then(|v|v.parse().ok()).unwrap_or(0) }
pub fn apply(module:&mut WatModule) {
    census(module);
    let functions=number("STARTUP_PAD_FUNCTIONS");
    let globals=number("STARTUP_PAD_GLOBALS");
    let types=number("STARTUP_PAD_TYPES");
    for i in 0..functions {
        let private=std::env::var_os("STARTUP_PAD_PRIVATE").is_some();
        let mut f=WatFunction::new(format!("{}startup_pad_fn_{i:06}",if private {"fs_web_"}else{""}));
        f.add_param("$x",&T::I32);f.add_result(T::I32);
        f.set_body(vec![W::local_get("$x"),W::i32_const(i as i32),W::I32Xor]);module.add_function(f);
    }
    for i in 0..globals {
        let name=format!("$startup_pad_global_{i:06}");
        module.globals.insert(name.clone().into(),Global{name:name.into(),ty:T::I32,mutable:true,init:vec![W::i32_const(i as i32)]});
    }
    for i in 0..types {
        module.add_type(format!("$StartupPadType{i:06}"),T::Struct(vec![StructField{name:Some("$link".into()),ty:if i==0 {T::I64} else {T::Ref(format!("$StartupPadType{:06}",i-1).into(),Nullable::True)},mutable:true},StructField{name:Some("$tag".into()),ty:T::I64,mutable:false}]));
    }
    if std::env::var_os("STARTUP_PAD_TEXT").is_some() {
        let mut f=WatFunction::new("startup_pad_text");f.add_param("$x",&T::I32);f.add_result(T::I32);
        let mut body=String::new();
        for i in 0..number("STARTUP_PAD_TEXT") {body.push_str(&format!("local.get $x i32.const 7 i32.rotl i32.const {} i32.xor local.set $x ",(i as u32).wrapping_mul(1664525).wrapping_add(1013904223) as i32));}
        body.push_str("local.get $x");f.set_body(vec![W::Identifier(body)]);module.add_function(f);
    }

}

fn census(module:&mut WatModule) {
    if std::env::var_os("STARTUP_CENSUS").is_none() {return;}
    for name in ["startup_census_data","startup_census_on","startup_census_count"] {
        let name=format!("${name}");module.globals.insert(name.clone().into(),Global{name:name.into(),ty:T::I32,mutable:true,init:vec![W::i32_const(0)]});
    }
    crate::target::add_wat_function(module,"startup_census_properties",&[],Some(T::I32),&[],"global.get $global_this ref.cast (ref $GlobalThis) struct.get $GlobalThis $properties struct.get $PropertyMap $size");
    crate::target::add_wat_function(module,"startup_census_begin",&[],None,&[],
        "i32.const 1 memory.grow i32.const 16 i32.shl global.set $startup_census_data i32.const 1 global.set $startup_census_on");
    crate::target::add_wat_function(module,"startup_census_note",&[("$key",T::I32)],None,&[("$i",T::I32)],r#"
        global.get $startup_census_on i32.eqz if return end
        i32.const 0 local.set $i
        block $done loop $next
            local.get $i global.get $startup_census_count i32.ge_u br_if $done
            global.get $startup_census_data local.get $i i32.const 2 i32.shl i32.add i32.load local.get $key i32.eq if return end
            local.get $i i32.const 1 i32.add local.set $i br $next
        end end
        global.get $startup_census_count i32.const 16384 i32.ge_u if unreachable end
        global.get $startup_census_data global.get $startup_census_count i32.const 2 i32.shl i32.add local.get $key i32.store
        global.get $startup_census_count i32.const 1 i32.add global.set $startup_census_count
    "#);
    for name in ["fs_global_get","fs_global_typeof"] {
        module.get_function_mut(name).unwrap().prepend_instructions(vec![W::local_get("$name"),W::call("$startup_census_note")]);
    }
    for name in ["get_variable","get_variable_for_typeof","fs_global_read"] {
        if let Some(f)=module.get_function_mut(name) {f.prepend_instructions(vec![W::Identifier("local.get $scope global.get $global_scope ref.eq if local.get $name call $startup_census_note end".into())]);}
    }
    if let Some(f)=module.get_function_mut("fs_scope_read") { f.prepend_instructions(vec![W::Identifier("local.get $scope global.get $global_scope ref.eq if local.get $scope struct.get $Scope $entries local.get $slot i32.const 1 i32.shl array.get $EntriesArray call $fs_binding_key call $startup_census_note end".into())]); }

}

pub fn skip_install(module:&mut WatModule) {
    if let Ok(skips)=std::env::var("STARTUP_SKIP_INSTALL") {
        for name in skips.split(',') {
            if let Some(f)=module.get_function_mut(name) { f.set_body(vec![]); }
            else {eprintln!("startup skip installer absent: {name}");}
        }
    }
}
