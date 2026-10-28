# Scope-backed compound bindings and local arguments

The binding optimizer recognizes static `$fs_resolve_binding` calls. A binding
whose address is resolved remains in its Scope: compound operations read and
write that reference directly. Independent bindings, such as `arguments` in a
loop updating other variables, can still use Wasm locals. Unknown resolver
shapes retain the conservative opaque fallback.

The regression checks optimized and unoptimized results, reassignment of
`arguments` through a compound operation, and the generated resolver and
local-access paths. The existing cached-outer-cell allocation/exception test
also passes. A separate pre-existing assertion in `binding_extensions` still
expects full localization of a function that falls back to scope lookups; it
was left unchanged and fails on both the baseline and this candidate.

An alternating local probe called a function summing eight `arguments` values
30,000 times per sample. Two runs of six samples had medians near 72–76 ms
before and 62–63 ms after. Other work was active, so this is a focused noisy
probe rather than a general throughput estimate. Source and Wasmtime
compilation were excluded from the guest timing. The generated Wasm grew from
1,069,647 to 1,091,319 bytes for this probe; the optimizer installs additional
support code when it can apply this fallback. No application RSS comparison was
made.
