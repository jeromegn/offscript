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
        let mut frozen = WatFunction::new("f0");
        frozen.add_param("$old1", &T::I32);
        frozen.add_param("$old2", &T::I32);
        original.add_function(frozen);
        original.freeze_functions();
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
        let mut dollar = original.get_function("f511").unwrap().clone();
        dollar.name = "$dollar".into();
        original.add_function(dollar);
        // A cloned module deliberately shares the input trees. Workers must
        // detach them and must never mutate this still-live owner.
        let before = original.to_string();
        let names: Vec<_> = (0..512)
            .map(|i| {
                if i % 2 == 0 {
                    format!("$f{i}")
                } else {
                    format!("f{i}")
                }
            })
            .collect();
        let mut names: Vec<_> = names.iter().map(String::as_str).collect();
        names[511] = "$$dollar";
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
        let mut local = original.clone();
        let result = super::with_threads(4, || super::local_functions(&mut local, &names, |module, name| {
            assert_eq!(module.all_functions().len(), 1);
            assert!(module.types.is_empty());
            let own = module.get_function_mut(name).unwrap();
            let next = own.add_local("$tmp", T::I32);
            own.body.borrow_mut().push(W::I32Const(7));
            (name.to_owned(), next)
        }));
        assert_eq!(result, expected);
        assert_eq!(local.to_string(), serial.to_string());
        // The shared owner is unchanged after every worker pass.
        let snapshot = original.to_string();
        assert_eq!(snapshot, before);
        let mut parallel = original.clone();
        super::with_threads(4, || super::functions(&mut parallel, &names, work));
        assert_eq!(original.to_string(), snapshot);
        assert_ne!(parallel.to_string(), before);
        // A prefixed and an unprefixed name resolve to the same slot.
        let duplicates: Vec<_> = (0..512).map(|i| if i % 2 == 0 { "f0" } else { "$f0" }).collect();
        let counters = super::with_threads(4, || {
            super::functions(&mut parallel, &duplicates, |module, name| {
                module
                    .get_function_mut(name)
                    .unwrap()
                    .add_local("$duplicate", T::I32)
            })
        });
        assert_eq!(
            counters,
            (1..=512)
                .map(|i| format!("$duplicate-{i}"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn exclusive_transfers_detach_nested_aliases_and_weak_handles() {
        use std::{rc::Rc, cell::RefCell};
        use tarnik_ast::{WatInstruction as W, Signature, owned::ExclusiveInstructions};
        for round in 0..32 {
            let child = Rc::new(RefCell::new(vec![W::I32Const(1)]));
            let weak = Rc::downgrade(&child);
            let tree = Rc::new(RefCell::new(vec![W::Block { label: "$a".into(), signature: Box::new(Signature::default()), instructions: child.clone() },
                W::Loop { label: "$b".into(), instructions: child.clone() },
                W::If { then: child.clone(), r#else: Some(child.clone()) },
                W::Try { try_block: child.clone(), catches: vec![("$tag".into(), child.clone())], catch_all: Some(child.clone()) }]));
            let root_weak = (round % 2 == 0).then(|| Rc::downgrade(&tree));
            let transfer = ExclusiveInstructions::take(tree);
            assert!(root_weak.is_none_or(|weak| weak.upgrade().is_none()));
            let worker = std::thread::spawn(move || {
                let tree = transfer.into_wrapped();
                fn check(list: &tarnik_ast::InstructionsListWrapped) {
                    assert_eq!((Rc::strong_count(list), Rc::weak_count(list)), (1, 0));
                    for instruction in list.borrow().iter() { crate::instruction_facts::children(instruction, check); }
                }
                check(&tree);
                let list = tree.borrow();
                let W::Block {instructions, ..} = &list[0] else { unreachable!() };
                assert_eq!((Rc::strong_count(instructions), Rc::weak_count(instructions)), (1, 0));
                instructions.borrow_mut().push(W::I32Const(2));
                drop(list);
                ExclusiveInstructions::take(tree)
            });
            child.borrow_mut().push(W::I32Const(3));
            let list = worker.join().unwrap().into_list();
            let W::Block {instructions, ..} = &list[0] else { unreachable!() };
            assert_eq!(*instructions.borrow(), [W::I32Const(1), W::I32Const(2)]);
            assert_eq!(*weak.upgrade().unwrap().borrow(), [W::I32Const(1), W::I32Const(3)]);
        }
    }

}

pub(crate) fn map<T: Send, U: Send>(
    jobs: Vec<T>,
    work: impl Fn(T) -> U + Sync,
) -> anyhow::Result<Vec<U>> {
    map_init(jobs, || (), |_, job| work(job))
}

/// Parsing needs the ordinary compiler thread's 16 MiB recursion budget;
/// local IR passes retain their existing, smaller stack reservation.
pub(crate) fn parse_map<T: Send, U: Send>(
    jobs: Vec<T>,
    work: impl Fn(T) -> U + Sync,
) -> anyhow::Result<Vec<U>> {
    map_init_stack(jobs, || (), |_, job| work(job), 16 * 1024 * 1024)
}

/// Worker state is constructed on the worker, so non-Send compiler views stay
/// local. Only the immutable interface and detached jobs cross threads.
pub(crate) fn map_init<T: Send, U: Send, S>(
    jobs: Vec<T>,
    init: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, T) -> U + Sync,
) -> anyhow::Result<Vec<U>> {
    map_init_stack(jobs, init, work, 8 * 1024 * 1024)
}

fn map_init_stack<T: Send, U: Send, S>(
    jobs: Vec<T>,
    init: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, T) -> U + Sync,
    stack_size: usize,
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
                .stack_size(stack_size)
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
    functions_mode::<true, U>(module, names, work)
}

/// A pass that inspects only its selected function needs neither other
/// signatures nor types. Reuse one slot per worker instead of cloning the
/// whole module interface. Cursor traversal/replacement is supported; operand
/// type/arity queries about other functions are intentionally unavailable.
pub(crate) fn local_functions<U: Send>(
    module: &mut tarnik_ast::WatModule,
    names: &[&str],
    work: impl Fn(&mut tarnik_ast::WatModule, &str) -> U + Sync,
) -> Vec<U> {
    functions_mode::<false, U>(module, names, work)
}

fn functions_mode<const SIGNATURES: bool, U: Send>(
    module: &mut tarnik_ast::WatModule,
    names: &[&str],
    work: impl Fn(&mut tarnik_ast::WatModule, &str) -> U + Sync,
) -> Vec<U> {
    use tarnik_ast::{WatFunction, WatModule, owned::ExclusiveFunction};
    if !eligible(names.len()) || module.all_functions().len() < 4096 {
        return names.iter().map(|name| work(module, name)).collect();
    }
    // Duplicate names can alias the same body; retain the ordinary path.
    let keys: Vec<_> = names.iter()
        .map(|name| module.get_function_key(name).expect("worker function"))
        .collect();
    let unique: std::collections::HashSet<_> = keys.iter().copied().collect();
    if unique.len() != names.len() {
        return names.iter().map(|name| work(module, name)).collect();
    }
    let signatures: Vec<_> = if SIGNATURES { module
        .all_functions()
        .into_iter()
        .filter(|f| {
            let visible = if f.name.starts_with('$') {
                module.get_function(&format!("${}", f.name))
            } else { module.get_function(&f.name) };
            visible.is_some_and(|visible| std::ptr::eq(*f, visible))
        })
        .map(|f| (f.name.clone(), f.params.clone(), f.results.clone()))
        .collect() } else { Vec::new() };
    let types = if SIGNATURES { module.types.clone() } else { Default::default() };
    let jobs = crate::timings::time("detach function trees", || {
        names
            .iter().zip(keys)
            .map(|(name, key)| {
                (
                    key,
                    (*name).to_owned(),
                    ExclusiveFunction::take(module.get_function_by_key_unchecked_mut(key)),
                )
            })
            .collect()
    });
    let results = crate::timings::time("local function workers", || {
        map_init(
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
                (view, None::<tarnik_ast::FunctionKey>)
            },
            |(view, current), (key, name, job)| {
                if SIGNATURES {
                    view.get_function_mut(&name).unwrap().replace(job.into_function());
                } else if let Some(current) = *current {
                    // get_function's one-slot scan handles the in-place name
                    // change, including names which themselves begin with `$`.
                    // Keep the index bounded instead of growing it per job.
                    view.get_function_by_key_unchecked_mut(current).replace(job.into_function());
                } else {
                    *current = Some(view.add_function(job.into_function()));
                }
                let result = work(view, &name);
                (
                    key,
                    ExclusiveFunction::take(view.get_function_mut(&name).unwrap()),
                    result,
                )
            },
        )
    })
    .expect("scoped compiler workers");
    crate::timings::time("restore function trees", || {
        results
            .into_iter()
            .map(|(key, function, result)| {
                module.get_function_by_key_unchecked_mut(key).replace(function.into_function());
                result
            })
            .collect()
    })
}
