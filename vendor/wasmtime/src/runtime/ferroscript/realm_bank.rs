//! Copy the two typed realm banks while the guest is suspended. The public
//! signature, global types and object layout are validated once per instance.
//! All addresses into the VMContext and moving heap are borrowed at the call.
use crate::prelude::*;
use crate::{
    Global, HeapType, Instance, Result, StorageType, StoreContextMut, Val, ValRaw, ValType,
};
use wasmtime_environ::{EntityIndex, GcLayout};

struct Plan {
    global: usize,
    saved: usize,
    count: usize,
    size: u32,
    first: usize,
    nonnull: Box<[usize]>,
}

pub(super) fn install<T: 'static>(
    mut store: StoreContextMut<'_, T>,
    instance: Instance,
) -> Result<()> {
    if store.engine().get_epoch_interruption()
        || store.engine().get_consume_fuel()
        || store.engine().get_guest_debug()
        || store.0.has_call_hooks()
        || !matches!(
            store.engine().get_collector(),
            Some(
                crate::Collector::Copying
                    | crate::Collector::MarkCompact
                    | crate::Collector::Generational
            )
        )
    {
        return Ok(());
    }
    let Some(slot) = instance.get_global(&mut store, "page_bank_transfer") else {
        return Ok(());
    };
    let Some((plan, ty)) = Plan::resolve(&mut store, instance, slot) else {
        return Ok(());
    };
    let module = store.0[instance.id].env_module().clone();
    // SAFETY: resolve requires exactly two non-null, final, concrete bank
    // references and one i32 result. An activation cannot move the heap
    // between reading those arguments and returning the initialized i32.
    let func = unsafe {
        let host = crate::func::HostFunc::scalar_import::<T, _, _>(
            store.engine(),
            ty,
            move |caller, args| {
                // With hooks the protected trampoline calls us with None. A hook
                // could have moved the heap; leave both reference slots unread.
                let copied = caller.is_some_and(|caller| {
                    crate::vm::Instance::borrow_leaf_store(caller, |store, id| {
                        id == instance.id.instance()
                            && alloc::sync::Arc::ptr_eq(store[instance.id].env_module(), &module)
                            && plan.transfer(
                                store,
                                caller.as_ptr().cast(),
                                (*args).get_anyref(),
                                (*args.add(1)).get_anyref(),
                            )
                    })
                });
                args.write(ValRaw::i32(i32::from(copied)));
                true
            },
            |_, _| unreachable!("the bank leaf always initializes its i32 result"),
        )?;
        host.into_func(store.0)?
    };
    slot.set(store, Val::FuncRef(Some(func)))
}

impl Plan {
    fn resolve<T>(
        store: &mut StoreContextMut<'_, T>,
        instance: Instance,
        slot: Global,
    ) -> Option<(Self, crate::FuncType)> {
        let ty = slot.ty(&*store);
        let HeapType::ConcreteFunc(sig) = ty.content().as_ref()?.heap_type() else {
            return None;
        };
        if !ty.mutability().is_var()
            || !matches!(slot.get(&mut *store), Val::FuncRef(None))
            || sig.params().len() != 2
            || sig.results().len() != 1
            || !sig.result(0)?.is_i32()
        {
            return None;
        }
        let param = sig.param(0)?;
        let reference = param.as_ref()?;
        let HeapType::ConcreteStruct(bank) = reference.heap_type() else {
            return None;
        };
        if !bank.finality().is_final()
            || reference.is_nullable()
            || !ValType::eq(&param, &sig.param(1)?)
        {
            return None;
        }
        let GcLayout::Struct(layout) = store.engine().signatures().layout(bank.type_index())?
        else {
            return None;
        };
        if layout.ferroscript_wrapper
            || layout.is_exception
            || bank.fields().len() != layout.fields.len()
        {
            return None;
        }
        let module = store.0[instance.id].env_module().clone();
        let first = layout.fields.iter().map(|f| f.offset as usize).min()?;
        let mut lanes = Vec::new();
        let mut padding = 0;
        let mut nonnull = Vec::new();
        for (index, field) in bank.fields().enumerate() {
            let at = layout.fields[index].offset as usize;
            if padding > 0 {
                if !field.mutability().is_var()
                    || !matches!(field.element_type(), StorageType::ValType(ValType::I32))
                {
                    return None;
                }
                let end = first + lanes.len() * 16;
                if at != end - padding * 4 {
                    return None;
                }
                padding -= 1;
                continue;
            }
            let i = lanes.len();
            let (name, save) = ['w', 'r'].into_iter().find_map(|kind| {
                let name = format!("bank/{i}{kind}");
                module
                    .strings
                    .get_atom(&name)
                    .filter(|atom| module.exports.get(atom).is_some())
                    .map(|_| (name, kind == 'w'))
            })?;
            let EntityIndex::Global(index) =
                *module.exports.get(&module.strings.get_atom(&name)?)?
            else {
                return None;
            };
            let index = module.defined_global_index(index)?;
            let global = instance.get_global(&mut *store, &name)?.ty(&*store);
            if !field.mutability().is_var() || !global.mutability().is_var() {
                return None;
            }
            let StorageType::ValType(field) = field.element_type() else {
                return None;
            };
            let (width, check) = match (global.content(), field) {
                (ValType::I32, ValType::I32) => (4, false),
                (ValType::I64, ValType::I64) => (8, false),
                (ValType::Ref(g), ValType::Ref(f))
                    if f.heap_type().is_vmgcref_type()
                        && HeapType::eq(g.heap_type(), f.heap_type())
                        && (f.is_nullable() || !g.is_nullable()) =>
                {
                    (4, !g.is_nullable() && f.is_nullable())
                }
                _ => return None,
            };
            if at != first + i * 16 {
                return None;
            }
            let offset = store.0[instance.id].global_ptr(index).addr().get()
                - store.0[instance.id].vmctx().addr().get();
            if width != (if i == 0 { 8 } else { 4 }) {
                return None;
            }
            if check {
                nonnull.push(at - first);
            }
            lanes.push((offset, save));
            padding = (16 - width) / 4;
        }
        let saved = lanes.iter().take_while(|(_, save)| *save).count();
        let count = lanes.len();
        let global = lanes.first()?.0;
        if padding != 0
            || saved == 0
            || first + count * 16 > layout.size as usize
            || lanes[saved..].iter().any(|(_, save)| *save)
            || lanes
                .iter()
                .enumerate()
                .any(|(i, (offset, _))| *offset != global + i * 16)
        {
            return None;
        }
        Some((
            Self {
                global,
                saved,
                count,
                size: layout.size,
                first,
                nonnull: nonnull.into_boxed_slice(),
            },
            sig.clone(),
        ))
    }

    #[inline(always)]
    fn transfer(
        &self,
        store: &mut crate::store::StoreOpaque,
        globals: *mut u8,
        source: u32,
        target: u32,
    ) -> bool {
        let Some(end) = source.checked_add(self.size) else {
            return false;
        };
        let Some(other_end) = target.checked_add(self.size) else {
            return false;
        };
        // Bounds are checked before changing any global or field.
        // The same live base/length pair that generated Wasm uses. Never
        // retain either between transfers: collection can replace the heap.
        let memory = unsafe { &*store.vm_store_context().gc_heap.get() };
        let heap = memory.base.as_ptr();
        let len = memory.current_length();
        if source == target
            || end as usize > len
            || other_end as usize > len
            || !store.unwrap_gc_store_mut().gc_heap.prepare_host_root_range(
                source + self.first as u32,
                source + (self.first + self.saved * 16) as u32,
            )
        {
            return false;
        }
        // SAFETY: exact typed bank operands, validated
        // non-overlapping fields and globals, live Store borrow, no safepoint.
        unsafe {
            self.copy(
                globals.add(self.global),
                heap.add(source as usize).cast(),
                heap.add(target as usize).cast(),
            )
        }
    }

    unsafe fn copy(&self, globals: *mut u8, from: *mut i32, to: *const i32) -> bool {
        // The portable load traps on null into a non-null global. Validate
        // every such field before modifying either bank and fall back on null.
        unsafe {
            let from = from.byte_add(self.first);
            let to = to.byte_add(self.first);
            if self.nonnull.iter().any(|&at| to.byte_add(at).read() == 0) {
                return false;
            }
            // Instance initialization zeroes all 16 bytes of every defined
            // global. The Wasm scalar store and Global::set_unchecked write
            // only their value lanes. Other instances can only alias these
            // exact typed cells. Unused lanes therefore carry only initialized
            // padding (or padding words from an earlier checked bank transfer).
            // Copy the 16-byte cells as bytes, preserving each actual GC root.
            unsafe fn move_cells(src: *const u8, dst: *mut u8, cells: usize) {
                unsafe {
                    core::arch::asm!(
                        "rep movsb",
                        inout("rsi") src => _, inout("rdi") dst => _,
                        inout("rcx") cells * 16 => _,
                        options(nostack, preserves_flags)
                    );
                }
            }
            move_cells(globals, from.cast(), self.saved);
            move_cells(to.cast(), globals, self.count);
        }
        true
    }
}
