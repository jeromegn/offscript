# Direct calls from units to the runtime

A `.tier` unit calls the shared runtime through an indirect function pointer in
its import slot. Applications make runtime calls from many call sites that each
run a few times per request, exceeding the CPU's indirect branch predictor
capacity.

On Linux x86-64, tiered Node and Fetch HTTP servers bypass the import slot using
direct `call rel32` instructions:

- **Enabled by default** on Linux x86-64 with a **32 MiB** per-engine private
  code page budget (`OFFSCRIPT_UNIT_LINK=32`). Set `OFFSCRIPT_UNIT_LINK=0` to
  disable. Always inactive (`offscript_links_imports() == false`) on non-Linux
  or non-x86-64 targets.
- Applies to **both** uncounted initial/warm `.tier` units (linking direct
  import-stub calls) and units with a [learned block layout](promoted-code.md)
  (linking only calls in blocks that executed during counting).
- Calls are bound while the file mapping is private and not executable, before
  `publish()`. Published code never changes and is never writable and executable
  at the same time.
- Any call out of `rel32` reach (2 GiB), over budget, or targeting an import not
  defined by the runtime keeps its local stub jumping through the import slot.
- Every instantiation and `replace_instance_module` checks that each linked
  import points to the exact bound function address. On a link mismatch during
  layout replacement, `learn.rs` retries once by loading the exact same verified
  image without links so the instance still leaves counting code behind.
- If binding fails during file mapping, the unit falls back to an ordinary
  unlinked load (logged once per process when `OFFSCRIPT_TIER_STATS` is set).

Binding makes modified code pages private to the process. Workers sharing an
engine and runtime share a single linked `Module` via a weak table keyed by
`(hash, len, runtime)`, charging the engine budget once and releasing the charge
as soon as the last user drops the module. Pages with the most call sites are
prioritized first within each unit.

The enabled/disabled state is part of the `.tier` cache stem so linked-stub and
plain artifacts stay separated; the MiB budget is not.

With verbose tier statistics enabled, the server logs `unit links` stats
(`modules`, `bound`, `far`, `over_budget`, `unmatched`, `private_bytes`).
