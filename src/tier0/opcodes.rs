// Logical discriminants index the handler and instruction-length vectors.
// The optional number in the declaration is the primary wire byte.
macro_rules! opcodes {
    (escape $escape:literal; enum Op { $($(#[$attr:meta])* $name:ident $(= $primary:literal)?,)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u16)]
        enum Op { $($(#[$attr])* $name,)* }

        impl Op {
            const ALL: &'static [Self] = &[$(Self::$name,)*];
            const NAMES: &'static [&'static str] = &[$(stringify!($name),)*];
            const ESCAPE: u8 = $escape;
            const WIRE: [u16; Self::ALL.len()] = $crate::tier0::opcodes::assign(
                [$(opcodes!(@byte $($primary)?),)*], Self::ESCAPE);

            fn emit(self, code: &mut Vec<u8>) {
                let wire = Self::WIRE[self as usize];
                if wire >= 256 { code.push(Self::ESCAPE); }
                code.push(wire as u8);
            }

            // Placement, feedback quickening and leaf recipes patch individual
            // bytes. Their fixed-width instruction families stay primary.
            const fn primary(self) -> u8 {
                let wire = Self::WIRE[self as usize];
                assert!(wire < 256, "a one-byte recipe requires a primary opcode");
                wire as u8
            }
        }
    };
    (@byte $byte:literal) => { $byte };
    (@byte) => { u16::MAX };
}

// A logical instruction index may exceed 255 even when its primary wire
// number is small. Assign dense secondary numbers in declaration order.
pub(super) const fn assign<const N: usize>(mut slots: [u16; N], escape: u8) -> [u16; N] {
    let mut used = [false; 256];
    used[escape as usize] = true;
    let mut next = 256;
    let mut i = 0;
    while i < N {
        if slots[i] == u16::MAX {
            assert!(next < 512, "secondary opcode table is full");
            slots[i] = next;
            next += 1;
        } else {
            let byte = slots[i] as usize;
            assert!(
                byte < 256 && !used[byte],
                "invalid or duplicate primary opcode"
            );
            used[byte] = true;
        }
        i += 1;
    }
    slots
}

pub(crate) fn census_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_TIER0_OPCODE_COUNTS").is_some())
}

pub(super) fn install_census(module: &mut tarnik_ast::WatModule) {
    use super::Op;
    use tarnik_ast::{Global, WasmType as T, WatInstruction as W};

    // Count by wire number here and translate on the host. The prefix's
    // counter has no corresponding logical opcode and is omitted on readout.
    let slots = 1 + Op::WIRE.iter().copied().max().unwrap();
    let name = "$fs_dispatch_counts";
    module.globals.insert(
        name.into(),
        Global {
            name: name.into(),
            ty: T::r#ref("$I64Array"),
            mutable: false,
            init: vec![W::Identifier(format!(
                "i32.const {slots} array.new_default $I64Array"
            ))],
        },
    );
    crate::ecmascript::raw(module, "fs_count_dispatch", &[("$wire", T::I32)], None, &[],
        "global.get $fs_dispatch_counts local.get $wire
         global.get $fs_dispatch_counts local.get $wire array.get $I64Array i64.const 1 i64.add array.set $I64Array");
}

/// Logical dispatch counts in a runtime prepared with FERROSCRIPT_TIER0_OPCODE_COUNTS.
/// Fused operations reached by falling through another handler do not redispatch.
pub fn opcode_counts<T: 'static>(
    store: &mut wasmtime::Store<T>,
    runtime: wasmtime::Instance,
) -> Vec<(&'static str, u64)> {
    let Some(counts) = runtime.get_global(&mut *store, "global/fs_dispatch_counts") else {
        return Vec::new();
    };
    let array = counts
        .get(&mut *store)
        .unwrap_anyref()
        .unwrap()
        .as_array(&*store)
        .unwrap()
        .unwrap();
    super::Op::NAMES
        .iter()
        .zip(super::Op::WIRE)
        .map(|(&name, wire)| {
            let count = array
                .get(&mut *store, u32::from(wire))
                .unwrap()
                .unwrap_i64() as u64;
            (name, count)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn new_primary_and_extended_handlers_can_have_wide_logical_indices() {
        let mut declared = [u16::MAX; 258];
        for (i, byte) in declared[..214].iter_mut().enumerate() {
            *byte = i as u16;
        }
        declared[256] = 219;
        let wire = super::assign(declared, 220);
        assert_eq!(wire[214], 256);
        assert_eq!(wire[255], 297);
        assert_eq!(wire[256], 219);
        assert_eq!(wire[257], 298);
    }
}
