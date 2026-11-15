//! Headless WPT realm host. Creates real same-store realms; supplies no DOM.
//! The driver adapts only the iframe lookup used by proto-from-ctor-realm.html.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result};
use ferroscript::{
    embedding,
    units::{self, Variant},
};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};
use wasmtime::{Engine, Module, Store};

fn main() -> Result<()> {
    ferroscript::with_guest_stack(|| {
        ferroscript::set_wat_text(false);
        let source = std::fs::read_to_string(std::env::args().nth(1).context("script.js")?)?;
        let mut config = ferroscript::runtime_config();
        config
            .consume_fuel(false)
            .epoch_interruption(false)
            .compiler_inlining(wasmtime::Inlining::No);
        let engine = Engine::new(&config).map_err(support::error)?;
        let runtime = units::runtime(Variant::Script, Default::default())?;
        let base = units::runtime_module(
            &engine,
            Variant::Script,
            Default::default(),
            &runtime.manifest.id,
            || Ok(runtime.wasm.clone()),
        )?;
        let unit = runtime.compile(&[&source, "__fsDrain();"], |translator, index| {
            if index != 0 {
                return;
            }
            let mut function = WatFunction::new("fs_wpt_create_realm");
            for (name, ty) in [
                ("$scope", T::r#ref("$Scope")),
                ("$this", T::Anyref),
                ("$arguments", T::r#ref("$JSArgs")),
                ("$meta", T::Anyref),
            ] {
                function.add_param(name, &ty);
            }
            function.add_result(T::Anyref);
            function.add_instruction(W::call("$fs_realm_create"));
            translator.module.add_function(function);
            let (name, _) = translator.module.add_data(
                "__wptCreateRealm"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            );
            translator
                .function_stack
                .last_mut()
                .unwrap()
                .add_instructions(vec![
                    W::global_get("$global_scope"),
                    W::ref_cast(T::r#ref("$Scope")),
                    W::i32_const(name as i32),
                    W::global_get("$global_scope"),
                    W::ref_cast(T::r#ref("$Scope")),
                    W::ref_func("$fs_wpt_create_realm"),
                    W::ref_null_any(),
                    W::call("$new_function"),
                    W::i32_const(1),
                    W::call("$declare_variable"),
                ]);
        })?;
        let module = Module::new(&engine, &unit.wasm).map_err(support::error)?;
        let mut store = Store::new(&engine, support::Host::default());
        ferroscript::configure_gc_heap(&mut store);
        let (instance, unit) =
            units::instantiate(&mut store, &support::linker(&engine)?, &base, &module)
                .map_err(support::error)?;
        embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
        let result = unit
            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .map_err(support::error)?
            .call(&mut store, ());
        print!("{}", String::from_utf8_lossy(&store.data().output));
        result.map_err(support::error)?;
        Ok(())
    })
}
