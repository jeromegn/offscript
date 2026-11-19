//! Store-bound host callbacks. Errors retain Wasmtime's pending JS exception.
use wasmtime::{AnyRef, AsContextMut, Instance, OwnedRooted, Rooted, TypedFunc};

type Value = Option<Rooted<AnyRef>>;
type Dispatch = TypedFunc<(OwnedRooted<AnyRef>, Value, Value, i32), ()>;

/// Resolve a Browser runtime's callback entries once at instance setup.
pub struct PageEntry {
    enter: TypedFunc<Rooted<AnyRef>, Value>,
    restore: TypedFunc<Value, ()>,
    call: TypedFunc<(Rooted<AnyRef>, Value, Value, i32), Value>,
    call_i32: TypedFunc<Rooted<AnyRef>, i32>,
    notify: TypedFunc<Rooted<AnyRef>, ()>,
    list: TypedFunc<i32, Option<OwnedRooted<AnyRef>>>,
    set: TypedFunc<(OwnedRooted<AnyRef>, i32, Rooted<AnyRef>), ()>,
    dispatch: Dispatch,
    drain: TypedFunc<(), ()>,
    idle: Option<wasmtime::ferroscript::PageIdle>,
}

/// A snapshot of listener identities in dispatch order. Drop it to release its GC root.
pub struct ListenerList {
    list: OwnedRooted<AnyRef>,
    dispatch: Dispatch,
}

impl PageEntry {
    pub fn new(mut store: impl AsContextMut, runtime: Instance) -> wasmtime::Result<Self> {
        let mut store = store.as_context_mut();
        wasmtime::ferroscript::prepare_realm_transfers(&mut store, runtime)?;
        Ok(Self {
            enter: runtime.get_typed_func(&mut store, "func/fs_realm_enter_probe")?,
            restore: runtime.get_typed_func(&mut store, "page_restore_realm")?,
            call: runtime.get_typed_func(&mut store, "page_call_listener")?,
            call_i32: runtime.get_typed_func(&mut store, "page_call_i32")?,
            notify: runtime.get_typed_func(&mut store, "page_notify")?,
            list: runtime.get_typed_func(&mut store, "page_listener_list")?,
            set: runtime.get_typed_func(&mut store, "page_listener_set")?,
            dispatch: runtime.get_typed_func(&mut store, "page_dispatch_listeners")?,
            idle: wasmtime::ferroscript::PageIdle::new(&mut store, runtime),
            drain: runtime.get_typed_func(&mut store, "page_drain_jobs")?,
        })
    }

    /// Enter the probe's realm. Keep the returned token in a live root scope
    /// and pass it to restore_realm when the host finishes in that realm.
    pub fn enter_realm(
        &self,
        store: impl AsContextMut,
        probe: Rooted<AnyRef>,
    ) -> wasmtime::Result<Value> {
        self.enter.call(store, probe)
    }

    /// Restore the token from enter_realm, including its single-realm null token.
    pub fn restore_realm(&self, store: impl AsContextMut, previous: Value) -> wasmtime::Result<()> {
        self.restore.call(store, previous)
    }

    /// Call with zero arguments (`None`) or one JS argument, including undefined
    /// (`Some(None)`). A reference result lives in the caller's root scope.
    pub fn call(
        &self,
        store: impl AsContextMut,
        function: Rooted<AnyRef>,
        receiver: Value,
        arg: Option<Value>,
    ) -> wasmtime::Result<Value> {
        self.call.call(
            store,
            (function, receiver, arg.flatten(), i32::from(arg.is_some())),
        )
    }

    /// Invoke a zero-argument callback and apply ECMAScript ToInt32 to its result.
    pub fn call_i32(
        &self,
        store: impl AsContextMut,
        function: Rooted<AnyRef>,
    ) -> wasmtime::Result<i32> {
        self.call_i32.call(store, function)
    }

    /// Invoke a zero-argument callback and discard its result in the guest.
    pub fn notify(
        &self,
        store: impl AsContextMut,
        function: Rooted<AnyRef>,
    ) -> wasmtime::Result<()> {
        self.notify.call(store, function)
    }

    pub fn listeners(
        &self,
        mut store: impl AsContextMut,
        functions: &[Rooted<AnyRef>],
    ) -> wasmtime::Result<ListenerList> {
        let mut store = store.as_context_mut();
        let count = i32::try_from(functions.len())
            .map_err(|_| wasmtime::format_err!("too many listeners"))?;
        let list = self
            .list
            .call(&mut store, count)?
            .ok_or_else(|| wasmtime::format_err!("missing listener list"))?;
        for (i, &function) in functions.iter().enumerate() {
            self.set
                .call(&mut store, (list.clone(), i as i32, function))?;
        }
        Ok(ListenerList {
            list,
            dispatch: self.dispatch.clone(),
        })
    }

    /// Drain engine jobs and finish the WeakRef checkpoint. Use page_jobs for an
    /// embedder-defined __ferroJobs hook.
    pub fn drain_jobs(&self, mut store: impl AsContextMut) -> wasmtime::Result<()> {
        if self
            .idle
            .as_ref()
            .is_some_and(|idle| idle.is_idle(&mut store))
        {
            return Ok(());
        }
        self.drain.call(store, ())
    }
}

impl ListenerList {
    /// One Wasm entry. Each listener runs in its own realm. A throw stops the
    /// sequence. The host chooses the job boundary separately.
    pub fn dispatch(
        &self,
        store: impl AsContextMut,
        receiver: Value,
        arg: Option<Value>,
    ) -> wasmtime::Result<()> {
        self.dispatch.call(
            store,
            (
                self.list.clone(),
                receiver,
                arg.flatten(),
                i32::from(arg.is_some()),
            ),
        )
    }
}
