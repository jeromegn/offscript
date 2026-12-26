//! Optional counters for the training window only. Read them just before
//! replacing counted code. Timings are collected with diagnostics disabled.
use tarnik_ast::{Global, WasmType as T, WatInstruction as W, WatModule};

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(feature = "adaptive-codegen")
        && *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_GUARD_STATS").is_some_and(|v| v == "1"))
}

pub(crate) const PREFIX: &str = "offscript.guards.";

pub(crate) fn install(module: &mut WatModule, names: &[&str]) {
    if !enabled() {
        return;
    }
    for &name in names {
        let key = format!("$fs_guard_{name}");
        module.globals.insert(
            key.clone().into(),
            Global {
                name: key.clone().into(),
                ty: T::I64,
                mutable: true,
                init: vec![W::I64Const(0)],
            },
        );
        module.add_export(format!("{PREFIX}{name}"), "global", key);
    }
}

pub(crate) fn count(name: &str) -> [W; 4] {
    let key = format!("$fs_guard_{name}");
    [
        W::global_get(&key),
        W::I64Const(1),
        W::I64Add,
        W::global_set(&key),
    ]
}

#[cfg(feature = "adaptive-codegen")]
pub(crate) fn report<T>(store: &mut wasmtime::Store<T>, instance: wasmtime::Instance) {
    if !enabled() {
        return;
    }
    let mut counters = std::collections::BTreeMap::new();
    for export in instance.exports(&mut *store) {
        if let Some(name) = export.name().strip_prefix(PREFIX).map(str::to_owned)
            && let Some(global) = export.into_global()
        {
            counters.insert(name, global);
        }
    }
    if !counters.is_empty() {
        let values = counters
            .into_iter()
            .map(|(name, g)| (name, g.get(&mut *store).i64()))
            .collect::<std::collections::BTreeMap<_, _>>();
        eprintln!("offscript-guard-counts: {}", serde_json::json!(values));
    }
}
