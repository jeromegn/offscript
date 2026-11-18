//! Guest adapters for JS Promise Integration. Imported JS functions return
//! through the host trampoline before the private Wasm suspend instruction.
use super::*;
use wasmtime::{CodeBuilder, Engine, FuncType, OwnedContinuation, OwnedContinuationLimit};

const MAX_ACTIVATIONS: usize = 32;
const MAX_SIGNATURES: usize = 64;
const MAX_IMPORTS: usize = 512;
const TRANSPORT: ValType = ValType::EXTERNREF;
const YIELD_TYPE: &str = "(param externref) (result externref)";

const CONTROL: &str = r#"(module
    (type $bridge (func (param funcref externref) (result externref)))
    (type $entry (func (param funcref funcref externref) (result externref)))
    (type $initial_stack (cont $entry))
    (type $resumed (func (param externref) (result externref)))
    (type $stack (cont $resumed))
    (import "host" "yield" (tag $yield (param externref) (result externref)))
    (global $saved (mut (ref null $stack)) (ref.null $stack))
    (func $entry (type $entry) (param $bridge funcref) (param $target funcref)
      (param $args externref) (result externref)
      local.get $target local.get $args
      local.get $bridge ref.cast (ref $bridge) call_ref $bridge)
    (elem declare func $entry)
    (func (export "start") (param funcref funcref externref) (result externref i32)
      ref.null $stack global.set $saved
      (block $pending (result externref (ref $stack))
        local.get 0 local.get 1 local.get 2 ref.func $entry cont.new $initial_stack
        resume $initial_stack (on $yield $pending)
        i32.const 0 return)
      global.set $saved i32.const 1)
    (func (export "resume") (param externref) (result externref i32)
      (block $pending (result externref (ref $stack))
        local.get 0 global.get $saved ref.as_non_null
        ref.null $stack global.set $saved
        resume $stack (on $yield $pending)
        i32.const 0 return)
      global.set $saved i32.const 1)
    (func (export "reject") (param exnref) (result externref i32)
      (block $pending (result externref (ref $stack))
        local.get 0 global.get $saved ref.as_non_null
        ref.null $stack global.set $saved
        resume_throw_ref $stack (on $yield $pending)
        i32.const 0 return)
      global.set $saved i32.const 1)
)"#;

pub(super) struct State {
    js: Arc<JsRuntime>,
    tag: Tag,
    control: Option<Module>,
    controls: Vec<Slot>,
    bridges: HashMap<u32, Func>,
    imports: HashMap<u32, Module>,
    import_count: usize,
}

struct JsRuntime {
    promise: TypedFunc<Js, Js>,
    attach: TypedFunc<(Js, Rooted<ArrayRef>), ()>,
    resolve: TypedFunc<(Js, Js), ()>,
}

#[derive(Clone, Copy)]
struct Control {
    instance: Instance,
    start: Func,
    resume: Func,
    reject: Func,
}

struct Slot {
    control: Control,
    owner: Weak<Activation>,
}

struct ReactionToken(Mutex<Option<Arc<Activation>>>);

struct Activation {
    lease: OwnedContinuation,
    control: Control,
    depth: usize,
}

fn compile(engine: &Engine, source: &str) -> Result<Module> {
    let bytes = wat::parse_str(source).map_err(|e| api(3, e.to_string()))?;
    let mut builder = CodeBuilder::new(engine);
    // SAFETY: these templates keep contrefs private, resume only through a
    // lease and return from the boundary gate before executing suspend.
    unsafe { builder.wasm_binary(&bytes, None)?.ferroscript_owned_continuations(); }
    Ok(builder.compile_module().map_err(|e| mapped(e, 4))?)
}

fn initialized<'a, T: Host>(
    r: &Runtime,
    s: &'a mut wasmtime::StoreContextMut<'_, T>,
) -> Result<&'a mut State> {
    if state(s).jspi.is_none() {
        let inst = r.fail.func().ferroscript_defining_instance(&mut *s)
            .ok_or_else(|| api(3, "Missing JSPI runtime"))?;
        let mut export = |name: &str| -> Result<Func> {
            inst.get_func(&mut *s, name).ok_or_else(|| api(3, "Missing JSPI runtime export"))
        };
        let promise = export("func/fs_web_asm_jspi_await")?;
        let attach = export("func/fs_web_asm_jspi_attach")?;
        let resolve = export("func/fs_web_asm_jspi_resolve")?;
        let js = Arc::new(JsRuntime {
            promise: promise.typed(&*s)?,
            attach: attach.typed(&*s)?,
            resolve: resolve.typed(&*s)?,
        });
        // The tag is Store-wide. Tag::new is only for exception tags with
        // no results. A private module defines the resumable tag instead.
        let module = compile(s.engine(), &format!("(module (tag (export \"yield\") {YIELD_TYPE}))"))?;
        let instance = Instance::new(&mut *s, &module, &[]).map_err(|e| mapped(e, 4))?;
        let tag = instance.get_tag(&mut *s, "yield").ok_or_else(|| api(3, "Missing JSPI yield tag"))?;
        state(s).jspi = Some(Box::new(State {
            js, tag, control: None, controls: Vec::new(), bridges: HashMap::new(),
            imports: HashMap::new(), import_count: 0,
        }));
    }
    Ok(state(s).jspi.as_deref_mut().unwrap())
}

fn types(types: &[ValType]) -> Result<String> {
    if types.len() > 32 || types.iter().any(concrete_type) {
        return Err(api(3, "Unsupported JSPI adapter signature"));
    }
    Ok(types.iter().map(|ty| reflected_value_type(ty, None)).collect::<Vec<_>>().join(" "))
}

fn get_args(len: usize) -> String {
    (0..len).map(|at| format!("local.get {at} ")).collect()
}

fn transport<T: Host>(r: &Runtime, s: &mut impl AsContextMut<Data = T>, value: Js) -> Result<Val> {
    r.from_js(s, value, &TRANSPORT)
}

fn return_values<T: Host>(r: &Runtime, s: &mut impl AsContextMut<Data = T>, values: &[Val]) -> Result<Js> {
    match values {
        [] => Ok(None),
        [value] => r.to_js(s, value),
        _ => {
            let mut out = Vec::with_capacity(values.len());
            for value in values {
                out.push(Val::AnyRef(r.to_js(&mut *s, value)?));
            }
            let out = ArrayRef::new_fixed(&mut *s, &r.args_pre, &out)?;
            Ok(r.list.call(s, out)?)
        }
    }
}

fn write_values<T: Host>(
    r: &Runtime,
    s: &mut impl AsContextMut<Data = T>,
    value: Js,
    types: &[ValType],
    out: &mut [Val],
) -> Result<()> {
    if types.len() == 1 {
        out[0] = r.from_js(s, value, &types[0])?;
    } else if !types.is_empty() {
        let values = r.results.call(&mut *s, (value, types.len() as i32))?;
        for (i, (ty, slot)) in types.iter().zip(out).enumerate() {
            let entry = arg(s, values, i as u32)?;
            *slot = r.from_js(&mut *s, entry, ty)?;
        }
    }
    Ok(())
}

fn import_result<T: Host>(r: &Runtime, c: &mut Caller<'_, T>, result: Result<()>) -> wasmtime::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(Failure::Host(e)) => Err(import_exception(r, &mut c.as_context_mut(), e)),
        Err(Failure::Api(kind, _)) => {
            let error = r.fail.call(&mut *c, kind as i32).unwrap_err();
            Err(import_exception(r, &mut c.as_context_mut(), error))
        }
    }
}

pub(super) fn import_callback<T: Host>(
    s: &mut wasmtime::StoreContextMut<'_, T>,
    value: Rooted<AnyRef>,
) -> Result<Js> {
    // The guest validates the marker brand and encodes its callable in a
    // private one-element JSArgs array. Author JS cannot manufacture JSArgs.
    let Some(array) = value.as_array(&*s)? else { return Ok(None) };
    if array.len(&*s)? != 1 { return Ok(None); }
    arg(s, array, 0)
}

pub(super) fn import<T: Host>(
    r: &Arc<Runtime>,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    callback: Rooted<AnyRef>,
    ty: FuncType,
) -> Result<Func> {
    let params = ty.params().collect::<Vec<_>>();
    let results = ty.results().collect::<Vec<_>>();
    if !params.iter().chain(&results).all(js_compatible) {
        return Err(api(1, "Suspending import signature cannot cross JavaScript"));
    }
    let key = ty.ferroscript_signature_id();
    initialized(r, s)?;
    if state(s).jspi.as_ref().unwrap().import_count == MAX_IMPORTS || state(s).reserved_functions >= MAX_FUNCTIONS as usize {
        return Err(api(1, "Suspending import quota exceeded"));
    }
    let st = state(s).jspi.as_deref_mut().unwrap();
    let js = st.js.clone();
    let tag = st.tag;
    let module = st.imports.get(&key).cloned();
    let module = match module {
        Some(module) => module,
        None => {
            if st.imports.len() == MAX_SIGNATURES {
                return Err(api(1, "Suspending signature quota exceeded"));
            }
            let p = types(&params)?;
            let q = types(&results)?;
            let arguments = get_args(params.len());
            let module = compile(s.engine(), &format!(
                "(module
                   (import \"host\" \"yield\" (tag $yield {YIELD_TYPE}))
                   (import \"host\" \"invoke\" (func $invoke (param {p}) (result externref)))
                   (import \"host\" \"convert\" (func $convert (param externref) (result {q})))
                   (func (export \"call\") (param {p}) (result {q})
                     {arguments} call $invoke suspend $yield call $convert))"
            ))?;
            state(s).jspi.as_mut().unwrap().imports.insert(key, module.clone());
            module
        }
    };
    state(s).jspi.as_mut().unwrap().import_count += 1;
    state(s).reserved_functions += 1;
    // Same lifetime as ordinary JS imports. This root owns the import
    // callback, never the activation's reactions or its returned promise.
    let callback = callback.to_owned_rooted(&mut *s)?;
    let runtime = r.clone();
    let invoke_ty = FuncType::new(s.engine(), params, [TRANSPORT]);
    let invoke = Func::new(&mut *s, invoke_ty, move |mut c, values, out| {
        c.data_mut().runtime_charge(0)?;
        let result = (|| -> Result<()> {
            sync_memories(&runtime, &mut c.as_context_mut())?;
            let mut small = [Val::AnyRef(None); 8];
            let mut large;
            let args = if values.len() <= small.len() {
                &mut small[..values.len()]
            } else {
                large = vec![Val::AnyRef(None); values.len()];
                &mut large
            };
            for (slot, value) in args.iter_mut().zip(values) {
                *slot = Val::AnyRef(runtime.to_js(&mut c, value)?);
            }
            let args = ArrayRef::new_fixed(&mut c, &runtime.args_pre, args)?;
            let f = callback.to_rooted(&mut c);
            let value = runtime.invoke.call(&mut c, (Some(f), args))?;
            let promise = js.promise.call(&mut c, value)?;
            out[0] = transport(&runtime, &mut c, promise)?;
            // No Rust or JS frame will remain between this check and suspend.
            if OwnedContinuation::check_current_suspend_boundary(&mut c).is_err() {
                return Err(api(5, "Invalid suspension boundary"));
            }
            Ok(())
        })();
        import_result(&runtime, &mut c, result)
    });
    let runtime = r.clone();
    let convert_ty = FuncType::new(s.engine(), [TRANSPORT], results.iter().cloned());
    let convert = Func::new(&mut *s, convert_ty, move |mut c, values, out| {
        let result = (|| -> Result<()> {
            let value = runtime.to_js(&mut c, &values[0])?;
            write_values(&runtime, &mut c, value, &results, out)
        })();
        import_result(&runtime, &mut c, result)
    });
    let instance = Instance::new(&mut *s, &module, &[tag.into(), invoke.into(), convert.into()])
        .map_err(|e| mapped(e, 1))?;
    instance.get_func(s, "call").ok_or_else(|| api(1, "Missing suspending import"))
}

fn bridge<T: Host>(
    r: &Arc<Runtime>,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    target: &Function,
) -> Result<Func> {
    let key = target.func.ty(&*s).ferroscript_signature_id();
    let st = state(s).jspi.as_mut().unwrap();
    if let Some(bridge) = st.bridges.get(&key) { return Ok(*bridge); }
    if st.bridges.len() == MAX_SIGNATURES {
        return Err(api(4, "Promising signature quota exceeded"));
    }
    let p = types(&target.params)?;
    let q = types(&target.results)?;
    let module = compile(s.engine(), &format!(
        "(module
           (type $target (func (param {p}) (result {q})))
           (import \"host\" \"args\" (func $args (param externref) (result {p})))
           (import \"host\" \"result\" (func $result (param {q}) (result externref)))
           (func (export \"call\") (param funcref externref) (result externref)
             local.get 1 call $args local.get 0 ref.cast (ref $target)
             call_ref $target call $result))"
    ))?;
    let runtime = r.clone();
    let types = target.params.clone();
    let ty = FuncType::new(s.engine(), [TRANSPORT], types.iter().cloned());
    let args = Func::new(&mut *s, ty, move |mut c, values, out| {
        let result = (|| -> Result<()> {
            let value = runtime.to_js(&mut c, &values[0])?;
            let values = js_array(&mut c, value)?;
            for (at, (ty, slot)) in types.iter().zip(out).enumerate() {
                let value = arg(&mut c, values, at as u32)?;
                *slot = runtime.from_js(&mut c, value, ty)?;
            }
            Ok(())
        })();
        import_result(&runtime, &mut c, result)
    });
    let runtime = r.clone();
    let ty = FuncType::new(s.engine(), target.results.iter().cloned(), [TRANSPORT]);
    let result = Func::new(&mut *s, ty, move |mut c, values, out| {
        let result = (|| -> Result<()> {
            let value = return_values(&runtime, &mut c, values)?;
            out[0] = transport(&runtime, &mut c, value)?;
            Ok(())
        })();
        import_result(&runtime, &mut c, result)
    });
    let instance = Instance::new(&mut *s, &module, &[args.into(), result.into()])
        .map_err(|e| mapped(e, 4))?;
    let bridge = instance.get_func(&mut *s, "call").ok_or_else(|| api(4, "Missing JSPI bridge"))?;
    state(s).jspi.as_mut().unwrap().bridges.insert(key, bridge);
    Ok(bridge)
}

fn activation<T: Host>(
    s: &mut wasmtime::StoreContextMut<'_, T>,
) -> Result<Arc<Activation>> {
    fn free(st: &State) -> Option<usize> {
        st.controls.iter().position(|slot| slot.owner.strong_count() == 0)
    }
    let st = state(s).jspi.as_mut().unwrap();
    if st.controls.len() == MAX_ACTIVATIONS && free(st).is_none() {
        // Collect abandoned reaction tokens before rejecting a new call.
        s.gc(None)?;
    }
    let st = state(s).jspi.as_mut().unwrap();
    let at = match free(st) {
        Some(i) => i,
        None => {
            if st.controls.len() == MAX_ACTIVATIONS {
                return Err(api(4, "Suspended WebAssembly activation limit exceeded"));
            }
            let tag = st.tag;
            let module = match st.control.clone() {
                Some(module) => module,
                None => {
                    let module = compile(s.engine(), CONTROL)?;
                    state(s).jspi.as_mut().unwrap().control = Some(module.clone());
                    module
                }
            };
            let instance = Instance::new(&mut *s, &module, &[tag.into()]).map_err(|e| mapped(e, 4))?;
            let mut get = |name| instance.get_func(&mut *s, name)
                .ok_or_else(|| api(4, "Missing JSPI control entry"));
            let control = Control { instance, start: get("start")?, resume: get("resume")?, reject: get("reject")? };
            let st = state(s).jspi.as_mut().unwrap();
            let index = st.controls.len();
            st.controls.push(Slot { control, owner: Weak::new() });
            index
        }
    };
    let control = state(s).jspi.as_mut().unwrap().controls[at].control;
    let lease = OwnedContinuation::ferroscript_js(&mut *s, control.instance, 0)
        .map_err(|e| mapped(e, 4))?; // Tags do not consume function indices.
    let run = Arc::new(Activation { lease, control, depth: state(s).depth });
    state(s).jspi.as_mut().unwrap().controls[at].owner = Arc::downgrade(&run);
    Ok(run)
}

pub(super) fn start<T: Host>(
    r: &Arc<Runtime>,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    target: Js,
    data: Js,
) -> Result<Js> {
    let Native::Function(target) = native(s, target)? else { return Err(api(3, "Expected Wasm export")) };
    if !target.js_compatible {
        return Err(api(3, "Promising export signature cannot cross JavaScript"));
    }
    let data = js_array(s, data)?;
    let args = arg(s, data, 0)?;
    let promise = arg(s, data, 1)?;
    let budget = arg(s, data, 2)?;
    initialized(r, s)?;
    let bridge = bridge(r, s, &target)?;
    let run = activation(s)?;
    let args = transport(r, s, args)?;
    let func = run.control.start;
    run_turn(r, s, run, func, &[Val::FuncRef(Some(bridge)), Val::FuncRef(Some(target.func)), args],
        promise, budget)
}

pub(super) fn resume<T: Host>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    handle: Js,
    data: Js,
    rejected: bool,
) -> Result<Js> {
    let handle = handle.ok_or_else(|| api(3, "Missing JSPI reaction"))?;
    let token = ExternRef::convert_any(&mut *s, handle)?;
    let run = token.data(&*s)?.and_then(|data| data.downcast_ref::<ReactionToken>())
        .and_then(|token| token.0.lock().unwrap().take())
        .ok_or_else(|| api(3, "Invalid JSPI reaction"))?;
    let data = js_array(s, data)?;
    let value = arg(s, data, 0)?;
    let roots = arg(s, data, 1)?;
    let roots = js_array(s, roots)?;
    let promise = arg(s, data, 2)?;
    let budget = arg(s, data, 3)?;
    let previous = state(s).depth;
    state(s).depth = run.depth;
    let result = (|| {
        let (func, argument) = if rejected {
            (run.control.reject, Val::ExnRef(Some(into_exception(r, s, value)?)))
        } else {
            (run.control.resume, transport(r, s, value)?)
        };
        // SAFETY: both are from the one affine Promise reaction record.
        unsafe { run.lease.restore_roots(&mut *s, roots)?; }
        run_turn(r, s, run.clone(), func, &[argument], promise, budget)
    })();
    state(s).depth = previous;
    if result.is_err() { run.lease.cancel(s)?; }
    result
}

fn run_turn<T: Host>(
    r: &Runtime,
    s: &mut wasmtime::StoreContextMut<'_, T>,
    run: Arc<Activation>,
    func: Func,
    args: &[Val],
    promise: Js,
    budget: Js,
) -> Result<Js> {
    let result = (|| -> Result<()> {
        let mut out = [Val::null_extern_ref(), Val::I32(0)];
        let result = run.lease.call(&mut *s, &func, args, &mut out);
        match result {
            Err(e) if e.is::<OwnedContinuationLimit>() => return Err(api(4, format!("{e:#}"))),
            other => finish_call(r, s, other)?,
        }
        let value = r.to_js(&mut *s, &out[0])?;
        let js = state(s).jspi.as_mut().unwrap().js.clone();
        if out[1].unwrap_i32() == 0 {
            js.resolve.call(&mut *s, (promise, value))?;
            return Ok(());
        }
        // Until attached, the hostcall scope roots both the pending promise
        // and snapshot. Afterwards only the Promise reaction owns these.
        let roots = unsafe { run.lease.park_roots(&mut *s, &r.args_pre) }
            .map_err(|e| mapped(e, 4))?;
        let token = ExternRef::new(&mut *s, ReactionToken(Mutex::new(Some(run.clone()))))?;
        let token = AnyRef::convert_extern(&mut *s, token)?;
        let roots = roots.to_anyref();
        let data = ArrayRef::new_fixed(&mut *s, &r.args_pre,
            &[Val::AnyRef(Some(token)), Val::AnyRef(Some(roots)), Val::AnyRef(promise), Val::AnyRef(budget)])?;
        js.attach.call(&mut *s, (value, data))?;
        Ok(())
    })();
    if result.is_err() { run.lease.cancel(s)?; }
    result.map(|()| None)
}
