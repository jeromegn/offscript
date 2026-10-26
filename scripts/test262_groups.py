"""Stable ownership for the pinned core/Annex B compatibility campaign.

Groups describe implementation ownership, never expected results or exclusions.
Feature tags add dependencies without moving tests out of their owning family.
"""
GROUPS = {
    '00-measurement': 'Harness and structured outcomes',
    '01-environment': 'Environments, objects and abstract operations',
    '02-language': 'Functions, classes, grammar and lowering',
    '03-scalars': 'Scalar builtins, strings, JSON and Date',
    '04-iteration': 'Arrays, collections, iterators and generators',
    '05-binary': 'ArrayBuffer, DataView and typed arrays',
    '06-async': 'Promises, async iteration and resource cleanup',
    '07-regexp': 'Regular expressions and string protocols',
    '08-dynamic': 'Modules, realms and dynamic compilation',
    '09-reflection': 'Proxy, Reflect and weak ownership',
    '10-agents': 'Shared memory, Atomics and agents',
    '11-temporal': 'Temporal',
    '12-annex-b': 'Legacy grammar and builtins',
}

BUILTINS = {
    '01-environment': 'Object global ThrowTypeError',
    '02-language': 'Function',
    '03-scalars': 'AggregateError BigInt Boolean Date Error Infinity JSON Math NaN NativeErrors Number String Symbol decodeURI decodeURIComponent encodeURI encodeURIComponent isFinite isNaN parseFloat parseInt undefined',
    '04-iteration': 'Array ArrayIteratorPrototype GeneratorFunction GeneratorPrototype Iterator Map MapIteratorPrototype Set SetIteratorPrototype StringIteratorPrototype',
    '05-binary': 'ArrayBuffer DataView TypedArray TypedArrayConstructors Uint8Array',
    '06-async': 'AsyncDisposableStack AsyncFromSyncIteratorPrototype AsyncFunction AsyncGeneratorFunction AsyncGeneratorPrototype AsyncIteratorPrototype DisposableStack Promise SuppressedError',
    '07-regexp': 'RegExp RegExpStringIteratorPrototype',
    '08-dynamic': 'eval',
    '09-reflection': 'FinalizationRegistry Proxy Reflect WeakMap WeakRef WeakSet',
    '10-agents': 'Atomics SharedArrayBuffer',
    '11-temporal': 'Temporal',
}
BUILTIN_GROUP = {name: group for group, names in BUILTINS.items() for name in names.split()}


def ownership(entry):
    if entry.get('scope') not in {'core', 'annexB', 'harness'}:
        return {'work_group': 'out-of-scope', 'dependencies': []}
    path = entry['path']
    parts = path.split('/')
    features = set(entry.get('features', []))
    if parts[0] == 'annexB':
        primary = '12-annex-b'
    elif parts[0] == 'harness':
        primary = '00-measurement'
    elif parts[0] == 'built-ins':
        # Unknown builtin families must be assigned deliberately on a pin update.
        primary = BUILTIN_GROUP[parts[1]]
    elif parts[0] == 'language':
        family = '/'.join(parts[1:3])
        if parts[1] in {'import', 'export', 'module-code', 'eval-code'} or family in {
                'expressions/dynamic-import', 'expressions/import.meta'}:
            primary = '08-dynamic'
        elif any(x in family for x in ('async', 'await', 'using')):
            primary = '06-async'
        elif family in {'literals/regexp'}:
            primary = '07-regexp'
        elif parts[1] in {'destructuring', 'rest-parameters'} or family in {
                'expressions/generators', 'expressions/yield', 'statements/generators', 'statements/for-of'}:
            primary = '04-iteration'
        elif parts[1] in {'block-scope', 'global-code', 'identifier-resolution', 'types'}:
            primary = '01-environment'
        else:
            primary = '02-language'
    else:
        # Excluded inventories remain visible, but are not campaign ownership.
        return {'work_group': 'out-of-scope', 'dependencies': []}
    dependencies = {'01-environment'} if primary not in {'00-measurement', '01-environment'} else set()
    for feature, group in [('Promise', '06-async'), ('async-iteration', '06-async'),
                           ('Symbol.iterator', '04-iteration'), ('generators', '04-iteration'),
                           ('TypedArray', '05-binary'), ('ArrayBuffer', '05-binary'),
                           ('Proxy', '09-reflection'), ('Reflect', '09-reflection'),
                           ('SharedArrayBuffer', '10-agents'), ('Atomics', '10-agents')]:
        if any(f == feature or f.startswith(feature + '.') for f in features):
            dependencies.add(group)
    dependencies.discard(primary)
    return {'work_group': primary, 'dependencies': sorted(dependencies)}
