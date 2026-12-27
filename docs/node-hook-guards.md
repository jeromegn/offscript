# Node hook guards & slot-indexed `AsyncLocalStorage`

## Epoch-validated hook guards and built-in protectors

The Node HTTP server skips parts of Node's stream, event and request-opening
machinery while the prototypes and constructors involved are unmodified.
`__es.node_guard(objects)` snapshots such holders and `__es.node_intact(token)`
checks whether they still have the same prototype, keys, attributes, values,
accessor functions and symbols. `fs_node_open_intact` and `fs_node_end_pinned`
perform the corresponding checks for one-step HTTP request open and response
end. Built-in protectors (`fs_array_iteration_intact`, `fs_array_species_intact`,
`fs_typedarray_species_intact`, and the `Promise` protector) check pinned
intrinsic cells on `for-of`, spread, array species, typed-array species and
`await`.

Once a guard or protector is stable, it pins its holders and validates in O(1)
by comparing two agent-wide epochs:

- `fs_watch_epoch` changes when a watched map gains, loses or reconfigures a
  key, leaves its compact form, or a watched `Object` changes prototype.
- `fs_pin_epoch` changes when a `PROPERTY_PINNED` property's value, attributes
  or accessor functions change in place, or its record is replaced, deleted,
  sealed or frozen, and when a watched pinned map's symbols, integrity level or
  `Function`/`GlobalThis` prototype change.

If either epoch differs, the guard falls back to its original full comparison.
An epoch change therefore never produces a false positive, only a full check
followed by re-pinning when still intact.

### `PROPERTY_PINNED`

`PROPERTY_PINNED` is bit 8 (`256`) of `Property.flags` and of a compact shape's
`attributes`. It is not a language attribute: writable, enumerable and
configurable bits keep their values so descriptors, inherited assignment and
enumeration are unchanged. Dictionary and symbol `Property` records receive the
bit in place. A non-empty compact map moves to a sibling shape with the same
parent, keys, slots and filter but its own id and non-null attributes array;
the transition table shares that sibling across equal layouts within existing
shape budgets.

Cached and inlined stores compare a shape id, require null attributes, or test
a property's flags mask (`281 = WRITABLE | GETTER | SETTER | PINNED`, or `257`
for symbol flag updates). All of these miss on a pinned property and fall
through to general writers that call `fs_pin_bump()`. Ordinary objects keep
their original shapes and fast stores.

**Rule for new in-place writers:** any new writer of `Property.value`,
`Property.flags`, a compact slot or an `AccessorMethod` must either test
`(flags & 281) == 1` (or `257` for symbol flag cells) before writing, or call
`fs_pin_bump()` when the previous flags contain `PROPERTY_PINNED`.

## Slot-indexed `AsyncLocalStorage`

Each `AsyncLocalStorage` instance receives a monotonic integer slot stored in
its private `#slot` field (bitwise-negated when disabled, encoding both enabled
state and slot index in one field). Active frames live in `fs_node_async_frame`
as immutable copy-on-write WasmGC structures manipulated by `__es.node_als_*`:

- Slots `0..63` use a dense `$AnyrefArray` trimmed to the highest active slot,
  stored directly in `fs_node_async_frame` without a wrapper object. Absent
  slots hold the private unobservable singleton `fs_node_als_empty`, keeping
  absent distinct from an explicit `undefined` store (`als.run(undefined, ...)`
  and `als.exit(...)` with a `defaultValue`).
- Slots `>= 64` use `FSNodeAsyncFrame` with compact parallel sparse arrays sized
  strictly to the number of active overflow stores in the frame, bounding memory
  even if many ephemeral instances are created.
- `run`, `exit`, `snapshot` and `bind` avoid allocating rest `...args` arrays on
  the common 0/1/2-extra-argument paths.
