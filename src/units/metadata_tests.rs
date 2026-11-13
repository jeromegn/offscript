//! Exercise the vendored metadata collections through their public API.
use anyhow::Result;
use wasmtime_environ::collections::TryClone;
use wasmtime_environ::{Atom, EntityIndex, EntityRef, FuncIndex, ModuleExports, StringPool};

#[test]
fn compact_metadata_string_pool_roundtrip() -> Result<()> {
    let mut original = StringPool::new();
    for s in ["z", "", "é", "a", "a\0b"] {
        original.insert(s)?;
    }
    let encoded = postcard::to_allocvec(&original)?;
    let mut pool: StringPool = postcard::from_bytes(&encoded)?;
    for s in ["z", "", "é", "a", "a\0b"] {
        assert_eq!(original.get_atom(s), pool.get_atom(s));
        assert_eq!(pool.insert(s)?, original.get_atom(s).unwrap());
    }
    assert_eq!(pool.get_atom("absent"), None);
    let clone = pool.try_clone()?;
    drop(original);
    let next = pool.insert("new")?;
    assert_eq!(&pool[next], "new");
    drop(pool);
    assert_eq!(&clone[clone.get_atom("é").unwrap()], "é");
    let encoded = postcard::to_allocvec(&["a", "a", "b"].as_slice())?;
    let mut pool: StringPool = postcard::from_bytes(&encoded)?;
    assert_eq!(pool.len(), 2);
    assert_eq!(pool.insert("b")?.index(), 1);
    Ok(())
}

fn entity(i: u32) -> EntityIndex {
    EntityIndex::Function(FuncIndex::from_u32(i))
}
#[test]
fn compact_metadata_exports_roundtrip() -> Result<()> {
    let (a, b, c) = (Atom::new(20), Atom::new(3), Atom::new(10));
    let mut original = ModuleExports::default();
    original.insert(a, entity(1))?;
    original.insert(b, entity(2))?;
    original.insert(c, entity(3))?;
    let bytes = postcard::to_allocvec(&original)?;
    let mut compact: ModuleExports = postcard::from_bytes(&bytes)?;
    assert_eq!(
        compact.iter().collect::<Vec<_>>(),
        original.iter().collect::<Vec<_>>()
    );
    assert_eq!(compact.get(&b), Some(&entity(2)));
    assert_eq!(compact.get(&Atom::new(11)), None);
    assert_eq!(postcard::to_allocvec(&compact)?, bytes);
    assert_eq!(compact.insert(b, entity(9))?, Some(entity(2)));
    compact.insert(Atom::new(1), entity(4))?;
    assert_eq!(
        compact.values().copied().collect::<Vec<_>>(),
        vec![entity(1), entity(9), entity(3), entity(4)]
    );
    let duplicate_bytes = postcard::to_allocvec(&[(a, entity(1)), (b, entity(2)), (a, entity(3))].as_slice())?;
    let duplicate: ModuleExports = postcard::from_bytes(&duplicate_bytes)?;
    assert_eq!(
        duplicate.iter().map(|(a, e)| (*a, *e)).collect::<Vec<_>>(),
        vec![(a, entity(3)), (b, entity(2))]
    );
    let bytes = postcard::to_allocvec(&ModuleExports::default())?;
    assert!(postcard::from_bytes::<ModuleExports>(&bytes)?.is_empty());
    Ok(())
}

#[test]
fn decoded_rec_groups_register_share_and_release_types() -> wasmtime::Result<()> {
    let mut config = crate::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::No).parallel_compilation(false);
    let engine = wasmtime::Engine::new(&config)?;
    let provider = wasmtime::Module::new(&engine, r#"(module
        (type $scalar (func (param i32) (result i32)))
        (rec
            (type $node (struct (field (mut (ref null $list)))))
            (type $list (array (mut (ref null $node)))))
        (type $accept (func (param (ref null $node)) (result i32)))
        (func (export "scalar") (type $scalar) local.get 0)
        (func (export "accept") (type $accept) local.get 0 ref.is_null))"#)?;
    // The same recursive types occur at different module indices. Linking
    // requires their canonical engine identities to agree across modules.
    let consumer = wasmtime::Module::new(&engine, r#"(module
        (rec
            (type $node (struct (field (mut (ref null $list)))))
            (type $list (array (mut (ref null $node)))))
        (type $accept (func (param (ref null $node)) (result i32)))
        (type $scalar (func (param i32) (result i32)))
        (import "m" "scalar" (func $scalar (type $scalar)))
        (import "m" "accept" (func $accept (type $accept)))
        (func (export "null") (result i32)
            i32.const 41 call $scalar ref.null $node call $accept i32.add)
        (func (export "node") (result i32)
            i32.const 41 call $scalar struct.new_default $node call $accept i32.add))"#)?;
    let provider_bytes = provider.serialize()?;
    let consumer_bytes = consumer.serialize()?;
    drop((provider, consumer));
    for _ in 0..3 {
        // SAFETY: these are unmodified artifacts from this engine above.
        let provider = unsafe { wasmtime::Module::deserialize(&engine, &provider_bytes)? };
        let consumer = unsafe { wasmtime::Module::deserialize(&engine, &consumer_bytes)? };
        let mut store = wasmtime::Store::new(&engine, ());
        let mut linker = wasmtime::Linker::new(&engine);
        let instance = wasmtime::Instance::new(&mut store, &provider, &[])?;
        linker.instance(&mut store, "m", instance)?;
        let instance = linker.instantiate(&mut store, &consumer)?;
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "null")?.call(&mut store, ())?, 42);
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "node")?.call(&mut store, ())?, 41);
        // Dropping the store and both modules releases the collection before
        // the next iteration registers the same types again.
    }
    Ok(())
}

#[test]
fn mapped_sorted_names_preserve_atoms_mutation_clone_and_validation() -> wasmtime::Result<()> {
    use std::sync::Arc;
    let names = ["z", "", "é", "a", "a\0b"];
    let mut source = StringPool::new();
    let atoms: Vec<_> = names
        .iter()
        .map(|s| source.insert(s))
        .collect::<Result<_, _>>()?;
    let owner = Arc::new(source.artifact_bytes().unwrap());
    assert_eq!(u32::from_le_bytes(owner[..4].try_into().unwrap()), u32::MAX);
    let mut mapped = StringPool::new();
    // SAFETY: mapped retains the immutable allocation independently.
    unsafe {
        mapped.use_artifact(owner.as_slice(), owner.clone())?;
    }
    drop(source);
    for (name, atom) in names.iter().zip(&atoms) {
        assert_eq!(mapped.get_atom(name), Some(*atom));
        assert_eq!(mapped.insert(name)?, *atom);
    }
    assert_eq!(mapped.get_atom("missing"), None);
    let original = mapped.try_clone()?;
    let appended = mapped.insert("new")?;
    assert_eq!(&mapped[appended], "new");
    assert_eq!(original.get_atom("new"), None);
    drop(owner);
    drop(mapped);
    for (name, atom) in names.iter().zip(&atoms) {
        assert_eq!(&original[*atom], *name);
    }
    let bytes = original.artifact_bytes().unwrap();
    let mut bad = bytes.clone();
    let order = 8 + names.len() * 4;
    bad[order..order + 4].copy_from_slice(&bytes[order + 4..order + 8]);
    let owner = Arc::new(bad);
    assert!(unsafe { StringPool::new().use_artifact(owner.as_slice(), owner.clone()) }.is_err());
    // The original packed-name format stays readable.
    let mut old = Vec::new();
    old.extend_from_slice(&(names.len() as u32).to_le_bytes());
    let mut end = 0u32;
    for name in names {
        end += name.len() as u32;
        old.extend_from_slice(&end.to_le_bytes());
    }
    for name in names {
        old.extend_from_slice(name.as_bytes());
    }
    let owner = Arc::new(old);
    let mut legacy = StringPool::new();
    unsafe {
        legacy.use_artifact(owner.as_slice(), owner.clone())?;
    }
    for (name, atom) in names.iter().zip(&atoms) {
        assert_eq!(legacy.get_atom(name), Some(*atom));
    }
    Ok(())
}

#[test]
fn mapped_name_cache_keeps_concurrent_colliding_queries_correct() -> wasmtime::Result<()> {
    use std::sync::Arc;
    let names: Vec<_> = (0..128).map(|i| format!("export/{i}/é\0end")).collect();
    let mut source = StringPool::new();
    let atoms: Vec<_> = names.iter().map(|s| source.insert(s)).collect::<Result<_, _>>()?;
    let image = Arc::new(source.artifact_bytes().unwrap());
    let mut mapped = StringPool::new();
    unsafe { mapped.use_artifact(image.as_slice(), image.clone())?; }
    // More distinct names than cache slots guarantees collisions. Readers
    // share one pool, so an incorrectly paired hash/Atom would be observable.
    std::thread::scope(|scope| {
        for lane in 0..4 {
            let (mapped, names, atoms) = (&mapped, &names, &atoms);
            scope.spawn(move || {
                for i in 0..4096 {
                    let index = (i*7+lane)%names.len();
                    assert_eq!(mapped.get_atom(&names[index]), Some(atoms[index]));
                }
            });
        }
    });
    Ok(())
}
