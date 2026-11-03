# Bound local promotion in kept environments

The existing 512-binding limit covered the full binding rewrite and fallback
binding caches, but not `plan_environments`. Functions with try/catch scopes
can take this kept-environment path and still promote hundreds of long-lived
root bindings into Wasm locals. Native exception/control-flow compilation then
has to account for those values across a large initializer's throwing calls.

All three paths now share `MAX_PROMOTED_BINDINGS`. A kept environment with more
than 512 root bindings retains its existing Scope cells instead of localizing
them. Closure identity, mutation, exception-visible updates and finally behavior
use the existing shared-slot implementation. Small functions retain local
promotion, and no native register-allocation or memory limit is relaxed.

The structural regression compiles 600- and 20-binding try/catch functions. It
asserts no binding-local references remain in the large function and that the
small function still uses them. The JavaScript regression exercises 600 mutable
bindings, captured closures, normal/exceptional returns, finally updates and GC
churn under optimized and unoptimized configurations. Both variants pass; 199
active library tests pass as well.

The triggering browser report was a YouTube eager-compilation allocation abort.
A successful fresh signed-out load does not reproduce every account/site variant;
this fixes the verified missing guard rather than proving the exact reported
allocation site. Browser runs keep their 8 GiB test-group limit.
