//! Monomorphized adapters for the page's numeric import ABI.
use super::{IMPORT_MODULE, Scalar, config};
use wasmtime::{Caller, FuncType, Linker, Result, ValRaw, ValType};

/// A full-width host policy key. Use as the first parameter of a realm-aware binding.
#[derive(Clone, Copy, Debug)]
pub struct CallingRealm(pub u64);
#[derive(Clone, Copy, Debug)]
pub struct Null;
#[derive(Clone, Copy, Debug)]
pub struct Undefined;

mod sealed {
    pub trait Value: Copy {
        // None denotes the implicit, untruncated realm key.
        const KIND: Option<super::Scalar>;
        fn load(v: &wasmtime::ValRaw) -> Self;
        fn store(self) -> wasmtime::ValRaw;
    }
    pub trait List {}
}
use sealed::Value;
macro_rules! value {
    ($t:ty, $kind:expr, $load:expr, $store:expr) => {
        impl Value for $t {
            const KIND: Option<Scalar> = $kind;
            #[inline]
            fn load(raw: &ValRaw) -> Self {
                ($load)(raw)
            }
            #[inline]
            fn store(self) -> ValRaw {
                ($store)(self)
            }
        }
    };
}
value!(i32, Some(Scalar::I32), ValRaw::get_i32, ValRaw::i32);
value!(u64, Some(Scalar::Handle), ValRaw::get_u64, ValRaw::u64);
value!(
    f64,
    Some(Scalar::Number),
    |v: &ValRaw| f64::from_bits(v.get_f64()),
    |v: f64| ValRaw::f64(v.to_bits())
);
value!(
    bool,
    Some(Scalar::Boolean),
    |v: &ValRaw| v.get_i32() != 0,
    |v| ValRaw::i32(i32::from(v))
);
value!(
    CallingRealm,
    None,
    |v: &ValRaw| CallingRealm(v.get_u64()),
    |v: CallingRealm| ValRaw::u64(v.0)
);
value!(Null, Some(Scalar::Null), |_| Null, |_| ValRaw::i32(2));
value!(Undefined, Some(Scalar::Undefined), |_| Undefined, |_| {
    ValRaw::i32(0)
});

/// A scalar, unit or flat Rust tuple. The implementation is sealed so the
/// declared signature proves how many initialized slots each adapter reads.
pub trait ScalarList: sealed::List + Copy + 'static {
    #[doc(hidden)]
    const KINDS: &'static [Option<Scalar>];
    #[doc(hidden)]
    unsafe fn read(p: *mut ValRaw) -> Self;
    #[doc(hidden)]
    unsafe fn write(self, p: *mut ValRaw);
    #[doc(hidden)]
    unsafe fn write_fields(self, p: *mut ValRaw);
}
impl<A: Value + 'static> sealed::List for A {}
impl<A: Value + 'static> ScalarList for A {
    const KINDS: &'static [Option<Scalar>] = &[A::KIND];
    #[inline]
    unsafe fn read(p: *mut ValRaw) -> Self {
        A::load(unsafe { &*p })
    }
    #[inline]
    unsafe fn write_fields(self, p: *mut ValRaw) {
        unsafe { p.write(self.store()) }
    }
    #[inline]
    unsafe fn write(self, p: *mut ValRaw) {
        if !matches!(A::KIND, Some(Scalar::Null | Scalar::Undefined)) {
            unsafe { p.write(self.store()) }
        }
    }
}
impl sealed::List for () {}
impl ScalarList for () {
    const KINDS: &'static [Option<Scalar>] = &[];
    unsafe fn read(_: *mut ValRaw) -> Self {}
    unsafe fn write(self, _: *mut ValRaw) {}
    unsafe fn write_fields(self, _: *mut ValRaw) {}
}
macro_rules! tuple {
    ($($t:ident:$i:tt),+) => {
        impl<$($t: Value + 'static),+> sealed::List for ($($t,)+) {}
        impl<$($t: Value + 'static),+> ScalarList for ($($t,)+) {
            const KINDS: &'static [Option<Scalar>] = &[$($t::KIND),+];
            #[inline] unsafe fn read(p: *mut ValRaw) -> Self {
                ($($t::load(unsafe { &*p.add($i) }),)+)
            }
            #[inline] unsafe fn write_fields(self, p: *mut ValRaw) {
                $(unsafe { p.add($i).write(self.$i.store()) };)+
            }
            #[inline] unsafe fn write(self, p: *mut ValRaw) {
                if !matches!(Self::KINDS, [Some(Scalar::Null | Scalar::Undefined)]) {
                    $(unsafe { p.add($i).write(self.$i.store()) };)+
                }
            }
        }
    };
}
tuple!(A:0);
tuple!(A:0,B:1);
tuple!(A:0,B:1,C:2);
tuple!(A:0,B:1,C:2,D:3);
tuple!(A:0,B:1,C:2,D:3,E:4);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8);

pub(super) fn primitive(ty: Option<Scalar>) -> ValType {
    match ty {
        None | Some(Scalar::Handle) => ValType::I64,
        Some(Scalar::Number) => ValType::F64,
        Some(Scalar::I32 | Scalar::Null | Scalar::Undefined | Scalar::Boolean) => ValType::I32,
        _ => unreachable!("string in scalar ABI"),
    }
}

/// Register a synchronous scalar operation. The Rust parameters and results
/// select its slot adapter once, when they are checked against the declaration.
pub fn link<T: 'static, P: ScalarList, R: ScalarList>(
    linker: &mut Linker<T>,
    name: &str,
    operation: impl Fn(P) -> R + Send + Sync + 'static,
) -> Result<()> {
    link_with_caller(
        linker,
        name,
        move |args| Some(operation(args)),
        |_, _| unreachable!("infallible scalar operation requested a Caller"),
    )
}

/// Link one declared operation. Return Some to complete the call or None
/// to delegate to the rooted callback with its original inputs.
pub fn link_with_caller<T: 'static, P: ScalarList, R: ScalarList>(
    linker: &mut Linker<T>,
    name: &str,
    fast: impl Fn(P) -> Option<R> + Send + Sync + 'static,
    slow: impl Fn(Caller<'_, T>, P) -> Result<R> + Send + Sync + 'static,
) -> Result<()> {
    let cfg = config();
    let op = cfg
        .bindings
        .iter()
        .find(|b| b.name == name)
        .ok_or_else(|| wasmtime::format_err!("unknown page binding {name}"))?;
    let realm = cfg.realm_ops.contains(&name);
    let expected = realm
        .then_some(None)
        .into_iter()
        .chain(op.params.iter().copied().map(Some));
    wasmtime::ensure!(
        P::KINDS.iter().copied().eq(expected)
            && R::KINDS
                .iter()
                .copied()
                .eq(op.results.iter().copied().map(Some)),
        "Rust signature differs from declaration for {name}"
    );
    wasmtime::ensure!(
        cfg.direct || op.results.len() < 2,
        "tuple requires configure_direct"
    );
    let results = match op.results {
        [Scalar::Null | Scalar::Undefined] => vec![],
        _ => R::KINDS.iter().copied().map(primitive).collect(),
    };
    let ty = FuncType::try_new(
        linker.engine(),
        P::KINDS.iter().copied().map(primitive),
        results,
    )?;
    // SAFETY: the validated signature and the sealed implementations above
    // agree on slot order, types and widths. Fallthrough never modifies inputs.
    unsafe {
        linker.ferroscript_scalar_import(
            IMPORT_MODULE,
            name,
            ty,
            move |p| {
                if let Some(result) = fast(P::read(p)) {
                    result.write(p);
                    return true;
                }
                false
            },
            move |caller, p| {
                slow(caller, P::read(p))?.write(p);
                Ok(())
            },
        )?;
    }
    Ok(())
}
