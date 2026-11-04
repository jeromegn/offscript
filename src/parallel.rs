//! Bounded compiler work over detached, owned function bodies. Results retain
//! source order; only immutable analysis is borrowed by the worker threads.
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

static THREADS: AtomicUsize = AtomicUsize::new(0);

/// Set the maximum workers per compiler pass. Zero restores automatic selection.
/// Configure once before starting compiles; concurrent compiles each have this budget.
/// This controls JS-to-Wasm work, independently of Wasmtime's native compiler.
pub fn set_compiler_threads(count: usize) {
    THREADS.store(count, Ordering::Relaxed);
}

/// The configured JS-to-Wasm worker budget. The default is the CPU affinity
/// count, capped at four; FERROSCRIPT_COMPILER_THREADS overrides the default.
pub fn compiler_threads() -> usize {
    let configured = THREADS.load(Ordering::Relaxed);
    if configured != 0 {
        return configured;
    }
    std::env::var("FERROSCRIPT_COMPILER_THREADS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n != 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(4)))
}

#[cfg(test)]
thread_local! { static OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) }; }

#[cfg(test)]
pub(crate) fn with_threads<T>(count: usize, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            OVERRIDE.set(self.0);
        }
    }
    let _reset = Reset(OVERRIDE.replace(Some(count)));
    work()
}

pub(crate) fn threads() -> usize {
    #[cfg(test)]
    if let Some(count) = OVERRIDE.get() {
        return count.max(1);
    }
    compiler_threads()
}

#[cfg(test)]
mod tests {
    #[test]
    fn scheduling_preserves_input_order() {
        super::with_threads(4, || {
            let result = super::map((0..100).collect(), |n| {
                if n % 7 == 0 {
                    std::thread::yield_now();
                }
                n * n
            })
            .unwrap();
            assert_eq!(result, (0..100).map(|n| n * n).collect::<Vec<_>>());
        });
    }

    #[test]
    fn function_workers_preserve_order_signatures_counters_and_shared_inputs() {
        use tarnik_ast::{Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};
        let mut original = WatModule::new();
        for i in 0..4096 {
            let mut function = WatFunction::new(format!("f{i}"));
            function.add_param("$arg", &T::I32);
            function.add_result(T::I32);
            function.add_local("$tmp", T::I32);
            function.set_body(vec![W::block(
                "$block",
                Signature::default(),
                vec![W::local_get("$arg"), W::call("$f0")],
            )]);
            original.add_function(function);
        }
        // A cloned module deliberately shares the input trees. Workers must
        // detach them and must never mutate this still-live owner.
        let before = original.to_string();
        let names: Vec<_> = (0..512).map(|i| format!("f{i}")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let work = |module: &mut WatModule, name: &str| {
            let (params, results) = tarnik_ast::cursor::stack_effect(module, &W::call("$f0"));
            assert_eq!((params, results), (1, 1));
            let function = module.get_function_mut(name).unwrap();
            let next = function.add_local("$tmp", T::I32);
            function.body.borrow_mut().push(W::I32Const(7));
            (name.to_owned(), next)
        };
        let mut serial = original.clone();
        for name in &names {
            let body = tarnik_ast::deep_clone_instructions(
                &serial.get_function(name).unwrap().body.borrow(),
            );
            serial.get_function_mut(name).unwrap().set_body(body);
        }
        let expected = super::with_threads(1, || super::functions(&mut serial, &names, work));
        for threads in [2, 4, 8] {
            let mut parallel = original.clone();
            let result =
                super::with_threads(threads, || super::functions(&mut parallel, &names, work));
            assert_eq!(result, expected);
            assert_eq!(parallel.to_string(), serial.to_string());
        }
        // The shared owner is unchanged after every worker pass.
        let snapshot = original.to_string();
        assert_eq!(snapshot, before);
        let mut parallel = original.clone();
        super::with_threads(4, || super::functions(&mut parallel, &names, work));
        assert_eq!(original.to_string(), snapshot);
        assert_ne!(parallel.to_string(), before);
    }
}

pub(crate) fn map<T: Send, U: Send>(
    jobs: Vec<T>,
    work: impl Fn(T) -> U + Sync,
) -> anyhow::Result<Vec<U>> {
    map_init(jobs, || (), |_, job| work(job))
}

/// Worker state is constructed on the worker, so non-Send compiler views stay
/// local. Only the immutable interface and detached jobs cross threads.
pub(crate) fn map_init<T: Send, U: Send, S>(
    jobs: Vec<T>,
    init: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, T) -> U + Sync,
) -> anyhow::Result<Vec<U>> {
    let count = threads().min(jobs.len());
    if count <= 1 {
        let mut state = init();
        return Ok(jobs.into_iter().map(|job| work(&mut state, job)).collect());
    }
    let jobs = Mutex::new(jobs.into_iter().enumerate());
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..count {
            let (jobs, work, init) = (&jobs, &work, &init);
            let handle = std::thread::Builder::new()
                .name("ferro-pass".into())
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, move || {
                    let mut state = init();
                    let mut done = Vec::new();
                    loop {
                        let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).next();
                        let Some((index, job)) = next else { break };
                        done.push((index, work(&mut state, job)));
                    }
                    done
                });
            match handle {
                Ok(handle) => handles.push(handle),
                Err(_) => break,
            }
        }
        let mut done = Vec::new();
        if handles.is_empty() {
            let mut state = init();
            loop {
                let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).next();
                let Some((index, job)) = next else { break };
                done.push((index, work(&mut state, job)));
            }
        }
        for handle in handles {
            done.extend(
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
        done.sort_unstable_by_key(|(index, _)| *index);
        Ok(done.into_iter().map(|(_, item)| item).collect())
    })
}

pub(crate) fn eligible(functions: usize) -> bool {
    functions >= 512 && threads() > 1
}

/// Run a local pass with only type and function signatures visible. The pass
/// must not read other bodies, allocate module data, or change signatures.
/// Global decisions/numbering belong outside this ordered barrier. Serial
/// callers keep the original representation and do not pay for detachment.
pub(crate) fn functions<U: Send>(
    module: &mut tarnik_ast::WatModule,
    names: &[&str],
    work: impl Fn(&mut tarnik_ast::WatModule, &str) -> U + Sync,
) -> Vec<U> {
    use tarnik_ast::{WatFunction, WatModule, owned::OwnedFunction};
    if !eligible(names.len()) || module.all_functions().len() < 4096 {
        return names.iter().map(|name| work(module, name)).collect();
    }
    // Duplicate names can alias the same body; retain the ordinary path.
    let unique: std::collections::HashSet<_> = names.iter().copied().collect();
    if unique.len() != names.len() {
        return names.iter().map(|name| work(module, name)).collect();
    }
    let signatures: Vec<_> = module
        .all_functions()
        .into_iter()
        .filter(|f| std::ptr::eq(*f, module.get_function(&f.name).unwrap()))
        .map(|f| (f.name.clone(), f.params.clone(), f.results.clone()))
        .collect();
    let types = module.types.clone();
    let jobs = names
        .iter()
        .map(|name| ((*name).to_owned(), OwnedFunction::take(module.get_function_mut(name).unwrap())))
        .collect();
    let results = map_init(
        jobs,
        || {
            let mut view = WatModule::new();
            view.types = types.clone();
            for (name, params, results) in &signatures {
                let mut function = WatFunction::new(name);
                function.params = params.clone();
                function.results = results.clone();
                view.add_function(function);
            }
            view
        },
        |view, (name, job)| {
            view.get_function_mut(&name)
                .unwrap()
                .replace(job.into_function());
            let result = work(view, &name);
            (
                OwnedFunction::take(view.get_function_mut(&name).unwrap()),
                result,
            )
        },
    )
    .expect("scoped compiler workers");
    results
        .into_iter()
        .map(|(function, result)| {
            let name = function.name.clone();
            module
                .get_function_mut(&name)
                .unwrap()
                .replace(function.into_function());
            result
        })
        .collect()
}
