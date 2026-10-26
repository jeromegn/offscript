#![cfg(feature = "http")]
use wasmtime::{
    ArrayRef, ArrayRefPre, ArrayType, FieldType, Mutability, RootScope, StorageType, Store, Val,
};

#[test]
fn scattered_byte_arrays_validate_types_lengths_and_survive_collection() {
    let engine = ferroscript::http::prepared::engine_with_gc_heap(Some(256 * 1024)).unwrap();
    let mut store = Store::new(&engine, ());
    let ty = ArrayType::new(&engine, FieldType::new(Mutability::Var, StorageType::I8));
    let allocator = ArrayRefPre::new(&mut store, ty);
    let data: Vec<u8> = (0..65537).map(|i| (i % 251) as u8).collect();
    let parts: &[&[u8]] = &[&[], &data[..3], &data[3..4099], &[], &data[4099..]];
    let kept = ArrayRef::new_from_i8_slices(&mut store, &allocator, parts).unwrap();
    let mut saved = kept.to_i8_vec(&mut store).unwrap();
    assert_eq!(saved, data);
    saved[0] ^= 255;
    assert_eq!(kept.to_i8_vec(&mut store).unwrap(), data);
    kept.set(&mut store, 1, Val::I32(255)).unwrap();
    assert_eq!(saved[1], data[1]);
    let mut expected = data.clone();
    expected[1] = 255;
    for _ in 0..80 {
        let mut scope = RootScope::new(&mut store);
        let temporary = ArrayRef::new_from_i8_slices(&mut scope, &allocator, parts).unwrap();
        assert_eq!(temporary.to_i8_vec(&mut scope).unwrap(), data);
    }
    store.gc(None).unwrap();
    assert_eq!(kept.to_i8_vec(&mut store).unwrap(), expected);
    assert_eq!(
        kept.to_i8_vec_range(&mut store, 3..4099).unwrap(),
        expected[3..4099]
    );
    assert!(
        kept.to_i8_vec_range(&mut store, 65537..65537)
            .unwrap()
            .is_empty()
    );
    for range in [9..8, 65537..65538, u32::MAX..u32::MAX, 0..u32::MAX] {
        assert!(kept.to_i8_vec_range(&mut store, range).is_err());
    }
    let snapshot = kept.to_i8_vec_range(&mut store, 3..4099).unwrap();
    kept.set(&mut store, 3, Val::I32(255)).unwrap();
    assert_eq!(snapshot, expected[3..4099]);
    expected[3] = 255;
    let empty = ArrayRef::new_from_i8_slices(&mut store, &allocator, &[]).unwrap();
    assert!(empty.to_i8_vec(&mut store).unwrap().is_empty());

    let wide = ArrayType::new(&engine, FieldType::new(Mutability::Var, StorageType::I16));
    let wide = ArrayRefPre::new(&mut store, wide);
    assert!(ArrayRef::new_from_i8_slices(&mut store, &wide, parts).is_err());
    let wide = ArrayRef::new(&mut store, &wide, &Val::I32(1), 2).unwrap();
    assert!(wide.to_i8_vec(&mut store).is_err());
    assert!(wide.to_i8_vec_range(&mut store, 0..1).is_err());
    // Repeated slices exercise checked combined-length overflow without a
    // huge allocation or invalid/fabricated Rust slices.
    let chunk = vec![0u8; 8 * 1024 * 1024];
    let too_long = vec![chunk.as_slice(); 512];
    assert!(ArrayRef::new_from_i8_slices(&mut store, &allocator, &too_long).is_err());
    assert_eq!(kept.to_i8_vec(&mut store).unwrap(), expected);
}
