//! Cross-document lookup indexes only nonempty registries. Each registry remains
//! owned by its realm; the directory roots a weak guard and no URL or Blob.
use super::{Host, RealmId, copy_bytes};
use wasmtime::ferroscript::{weak_ref_get_scoped, weak_ref_new_scoped};
use wasmtime::{AnyRef, Caller, Instance, Linker, OwnedRooted, RootScope, Rooted, TypedFunc};

const MAX_REGISTRIES: usize = 1024;
type Lookup = TypedFunc<(Rooted<AnyRef>, Rooted<AnyRef>), Option<Rooted<AnyRef>>>;

pub(super) struct Registry {
    pub(super) owner: RealmId,
    runtime: Instance,
    guard: OwnedRooted<AnyRef>,
}
impl Registry {
    pub(super) fn diagnostic_root(&self, label: &mut impl FnMut(&AnyRef, String)) {
        label(&self.guard, "fetch Blob registry guard".into());
    }
}


pub(super) struct CachedLookup {
    runtime: Instance,
    lookup: Lookup,
}

// Cache one typed export per Store, initialized only by a foreign lookup.
// There are no GC roots in this cache.
fn lookup_function<T: Host>(c: &mut Caller<'_, T>, runtime: Instance) -> wasmtime::Result<Lookup> {
    let cache = &c.data_mut().ferroscript_mut().init_fetches().blob_lookup;
    if let Some(cached) = cache {
        if cached.runtime == runtime {
            return Ok(cached.lookup.clone());
        }
    }
    let lookup: Lookup = runtime.get_cached_typed_func(&mut *c, export_key!("ferroscript.fetch.blob_lookup"))?;
    c.data_mut().ferroscript_mut().init_fetches().blob_lookup = Some(Box::new(CachedLookup {
        runtime,
        lookup: lookup.clone(),
    }));
    Ok(lookup)
}

fn directory<'a, T: Host>(c: &'a mut Caller<'_, T>) -> &'a mut Vec<Registry> {
    &mut c.data_mut().ferroscript_mut().init_fetches().registries
}

fn remove<T: Host>(c: &mut Caller<'_, T>, i: usize) {
    let items = directory(c);
    items.swap_remove(i);
    if items.is_empty() {
        *items = Vec::new();
    }
}

fn register<T: Host>(
    mut c: Caller<'_, T>,
    realm: i64,
    registry: Option<Rooted<AnyRef>>,
    add: i32,
) -> wasmtime::Result<i32> {
    let registry = registry.ok_or_else(|| wasmtime::format_err!("missing blob registry"))?;
    let owner = realm as RealmId;
    let runtime = c.ferroscript_instance();
    if add == 0 || directory(&mut c).len() == MAX_REGISTRIES {
        let mut i = 0;
        while i < directory(&mut c).len() {
            let entry = &directory(&mut c)[i];
            if add == 0 && (entry.owner != owner || entry.runtime != runtime) {
                i += 1;
                continue;
            }
            let guard = entry.guard.clone();
            let mut scope = RootScope::new(&mut c);
            let guard = guard.to_rooted(&mut scope);
            let current = weak_ref_get_scoped(&mut scope, guard)?;
            let revoked = match current {
                Some(r) if add == 0 => Rooted::ref_eq(&scope, &r, &registry)?,
                _ => false,
            };
            let dead = current.is_none();
            drop(scope);
            if dead || revoked {
                remove(&mut c, i);
            } else {
                i += 1;
            }
            if revoked {
                break;
            }
        }
    }
    if add == 0 {
        return Ok(1);
    }
    if directory(&mut c).len() == MAX_REGISTRIES {
        return Ok(0);
    }
    let guard = weak_ref_new_scoped(&mut c, registry)?.to_owned_rooted(&mut c)?;
    directory(&mut c).push(Registry {
        owner,
        runtime,
        guard,
    });
    Ok(1)
}

fn find<T: Host>(
    mut c: Caller<'_, T>,
    realm: i64,
    url: Option<Rooted<AnyRef>>,
    key: Option<Rooted<AnyRef>>,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let key = key.ok_or_else(|| wasmtime::format_err!("missing blob key"))?;
    if c.data_mut()
        .ferroscript_mut()
        .pending_fetches()
        .is_none_or(|p| p.registries.is_empty())
    {
        return Ok(None);
    }
    let runtime = c.ferroscript_instance();
    let lookup = lookup_function(&mut c, runtime)?;
    let mut i = 0;
    while i < directory(&mut c).len() {
        let entry = &directory(&mut c)[i];
        if entry.runtime != runtime {
            i += 1;
            continue;
        }
        let (owner, guard) = (entry.owner, entry.guard.clone());
        let mut scope = RootScope::new(&mut c);
        let guard = guard.to_rooted(&mut scope);
        let Some(table) = weak_ref_get_scoped(&mut scope, guard)? else {
            drop(scope);
            remove(&mut c, i);
            continue;
        };
        if let Some(blob) = lookup.call(&mut scope, (table, key))? {
            let blob = blob.to_owned_rooted(&mut scope)?;
            drop(scope);
            let bytes = copy_bytes(
                &mut c,
                url.ok_or_else(|| wasmtime::format_err!("missing blob URL"))?,
            )?;
            let url = std::str::from_utf8(&bytes).map_err(|e| wasmtime::format_err!("{e}"))?;
            return Ok(c
                .data()
                .allow_cross_realm_blob_fetch(realm as u64, url, owner)
                .then(|| blob.to_rooted(&mut c)));
        }
        i += 1;
    }
    Ok(None)
}

pub(super) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap("ferroscript:fetch", "registry", register::<T>)?;
    linker.func_wrap("ferroscript:fetch", "blob", find::<T>)?;
    Ok(())
}
