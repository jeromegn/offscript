//! Recyclable page-backed storage for the canonical ABI's linear-memory buffers.
//! GC values remain in the Wasm GC heap. Blocks are reusable, but are neither
//! split nor coalesced; this is a correctness baseline for infrequent ABI buffers.
use tarnik_ast::{Global, WasmType as T, WatFunction, WatInstruction as W, WatModule};

// The legacy-EH compatibility pass expects one control instruction per line.
pub(crate) fn flat_body(body: &str) -> String {
    let mut output = String::new();
    let mut words = body.split_whitespace().peekable();
    while let Some(word) = words.next() {
        if matches!(word, "if" | "else" | "end" | "block" | "loop" | "try_table") {
            output.push('\n');
            output.push_str(word);
            if matches!(word, "block" | "loop") && words.peek().is_some_and(|s| s.starts_with('$'))
            {
                output.push(' ');
                output.push_str(words.next().unwrap());
            }
            output.push('\n');
        } else if matches!(word, "array.new_default" | "struct.new") {
            output.push('\n');
            output.push_str(word);
            output.push(' ');
            output.push_str(words.next().expect("allocation type"));
            output.push('\n');
        } else {
            output.push_str(word);
            output.push(' ');
        }
    }
    output.push('\n');
    output
}

pub(crate) fn install(module: &mut WatModule) {
    module.globals.insert(
        "$fs_linear_blocks".into(),
        Global {
            name: "$fs_linear_blocks".into(),
            ty: T::I32,
            mutable: true,
            init: vec![W::i32_const(0)],
        },
    );
    for (name, params, result, locals, body) in [
        (
            "fs_linear_find",
            vec!["$ptr", "$size"],
            true,
            vec!["$block"],
            r#"
          global.get $fs_linear_blocks local.set $block
          block $missing loop $scan
            local.get $block i32.eqz br_if $missing
            local.get $block i32.load offset=8 local.get $ptr i32.eq
            if
              local.get $block i32.load offset=4 i32.eqz if unreachable end
              local.get $size local.get $block i32.load offset=12 i32.gt_u if unreachable end
              local.get $block return
            end
            local.get $block i32.load local.set $block br $scan
          end end
          unreachable
        "#,
        ),
        (
            "fs_linear_alloc",
            vec!["$align", "$size"],
            true,
            vec!["$block", "$ptr", "$pages", "$capacity"],
            r#"
          local.get $align i32.eqz if unreachable end
          local.get $align i32.const 65536 i32.gt_u if unreachable end
          local.get $align local.get $align i32.const 1 i32.sub i32.and if unreachable end
          local.get $size i32.const 1073741824 i32.gt_u if unreachable end
          global.get $fs_linear_blocks local.set $block
          block $grow loop $scan
            local.get $block i32.eqz br_if $grow
            local.get $block i32.load offset=4 i32.eqz
            local.get $block i32.load offset=12 local.get $size i32.ge_u i32.and
            local.get $block i32.load offset=8 local.get $align i32.const 1 i32.sub i32.and i32.eqz i32.and
            if
              local.get $block i32.const 1 i32.store offset=4
              local.get $block i32.load offset=8 return
            end
            local.get $block i32.load local.set $block br $scan
          end end
          local.get $size local.get $align i32.add i32.const 65551 i32.add
          i32.const 16 i32.shr_u local.tee $pages
          memory.grow local.tee $block i32.const -1 i32.eq if unreachable end
          local.get $block i32.const 16 i32.shl local.set $block
          local.get $block i32.const 16 i32.add local.get $align i32.const 1 i32.sub i32.add
          i32.const 0 local.get $align i32.sub i32.and local.set $ptr
          local.get $block global.get $fs_linear_blocks i32.store
          local.get $block i32.const 1 i32.store offset=4
          local.get $block local.get $ptr i32.store offset=8
          local.get $block local.get $pages i32.const 16 i32.shl
          local.get $ptr local.get $block i32.sub i32.sub i32.store offset=12
          local.get $block global.set $fs_linear_blocks
          local.get $ptr
        "#,
        ),
        (
            "cabi_realloc",
            vec!["$old_ptr", "$old_size", "$align", "$new_size"],
            true,
            vec!["$block", "$ptr", "$copy"],
            r#"
          local.get $old_ptr
          if
            local.get $old_ptr local.get $old_size call $fs_linear_find local.set $block
          else
            local.get $old_size if unreachable end
          end
          local.get $new_size i32.eqz
          if
            local.get $block if local.get $block i32.const 0 i32.store offset=4 end
            i32.const 0 return
          end
          local.get $align local.get $new_size call $fs_linear_alloc local.set $ptr
          local.get $old_ptr
          if
            local.get $old_size local.set $copy
            local.get $new_size local.get $copy i32.lt_u
            if local.get $new_size local.set $copy end
            local.get $ptr local.get $old_ptr local.get $copy memory.copy
            local.get $block i32.const 0 i32.store offset=4
          end
          local.get $ptr
        "#,
        ),
        (
            "canonical_abi_free",
            vec!["$ptr", "$size"],
            false,
            vec![],
            r#"
          local.get $ptr
          if local.get $ptr local.get $size call $fs_linear_find i32.const 0 i32.store offset=4 end
        "#,
        ),
    ] {
        let mut function = WatFunction::new(name);
        for param in params {
            function.add_param(param, &T::I32);
        }
        if result {
            function.add_result(T::I32);
        }
        for local in locals {
            function.add_local_exact(local, T::I32);
        }
        function.add_instruction(W::Identifier(flat_body(body)));
        if let Some(existing) = module.get_function_mut(name) {
            existing.replace(function);
        } else {
            module.add_function(function);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn allocations_are_disjoint_aligned_recyclable_and_realloc_preserves_bytes() {
        let mut module = tarnik_ast::WatModule::new();
        super::install(&mut module);
        let functions = [
            "fs_linear_find",
            "fs_linear_alloc",
            "cabi_realloc",
            "canonical_abi_free",
        ]
        .map(|name| module.get_function(name).unwrap().to_string())
        .join("\n");
        let wat = format!(
            "(module (memory (export \"memory\") 1) (global $fs_linear_blocks (mut i32) (i32.const 0)) {functions} (export \"alloc\" (func $cabi_realloc)) (export \"free\" (func $canonical_abi_free)))"
        );
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, wat).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let alloc = instance
            .get_typed_func::<(i32, i32, i32, i32), i32>(&mut store, "alloc")
            .unwrap();
        let free = instance
            .get_typed_func::<(i32, i32), ()>(&mut store, "free")
            .unwrap();
        let memory = instance.get_memory(&mut store, "memory").unwrap();
        let a = alloc.call(&mut store, (0, 0, 16, 100)).unwrap();
        let b = alloc.call(&mut store, (0, 0, 65536, 70000)).unwrap();
        assert_eq!(a % 16, 0);
        assert_eq!(b % 65536, 0);
        assert!(b >= a + 100);
        memory.write(&mut store, a as usize, &[42; 100]).unwrap();
        let c = alloc.call(&mut store, (a, 100, 32, 200000)).unwrap();
        assert_eq!(
            &memory.data(&store)[c as usize..c as usize + 100],
            &[42; 100]
        );
        assert_eq!(alloc.call(&mut store, (0, 0, 16, 100)).unwrap(), a);
        free.call(&mut store, (b, 70000)).unwrap();
        let pages = memory.size(&store);
        for _ in 0..100 {
            let p = alloc.call(&mut store, (0, 0, 65536, 70000)).unwrap();
            assert_eq!(p, b);
            free.call(&mut store, (p, 70000)).unwrap();
        }
        assert_eq!(memory.size(&store), pages);
        assert!(alloc.call(&mut store, (0, 0, 3, 100)).is_err());
        assert!(free.call(&mut store, (b, 70000)).is_err());
    }
}
