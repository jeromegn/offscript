'use strict';
// Wave 5 Track C regressions:
// 1. Unrestricted live-shape-guarded `for..in` EnumCache cursor reads after
//    calls/branches and multiple reads per iteration (normalizeProps-style),
//    plus mid-loop deletion, getter conversion, dictionary transition,
//    prototype mutation, non-enumerable properties, integer-indexed keys,
//    reassigned receiver, and reassigned key.
// 2. Bimorphic (2-shape) & 4-way polymorphic compact read ICs, straight-line
//    multi-read receiver hoisting across wide-arg calls, and mid-body guards
//    in both small and large (> INLINE_CALLER_SIZE) promoted functions.
// 3. Boolean-producer truthiness elision (`instanceof`, dynamic `k in obj`,
//    literal `'k' in obj`, `delete`, `Boolean(...)`, `!!`, Proxy traps, and
//    custom `Symbol.hasInstance`).

function emit(label, value) {
    console.log(label + ': ' + value);
}

// --- 1. Unrestricted for..in EnumCache cursor reads ---
const configKeys = new Set(['key', 'innerHTML', 'textContent']);
function isUnsafeKey(k) {
    return k === '__proto__' || k === 'constructor';
}

function normalizeLike(tag, input, hook) {
    let out = '';
    for (const prop in input) {
        if (isUnsafeKey(prop)) continue;
        const isData = prop.startsWith('data-');
        const isCfg = configKeys.has(prop);
        if (hook) hook(input, prop);
        // Read AFTER calls and branches, plus a second read in a nested branch.
        const value = input[prop];
        if (isCfg) {
            tag[prop] = value;
            out += 'cfg:' + prop + '=' + String(input[prop]) + ';';
        } else if (isData) {
            tag.props[prop] = String(value);
            out += 'data:' + prop + '=' + String(value) + ';';
        } else {
            tag.props[prop] = value;
            out += 'p:' + prop + '=' + String(value) + ';';
        }
    }
    return out;
}

// Warm up so normalizeLike promotes to full tier.
for (let i = 0; i < 80; i++) {
    normalizeLike(
        { tag: 'meta', props: {} },
        { name: 'desc', 'data-id': i, key: 'k' + (i % 3), content: 'v' },
        null,
    );
}

emit('forin-plain', normalizeLike({ tag: 'meta', props: {} }, { name: 'a', 'data-x': 1, key: 'k0' }, null));

// Mid-loop value mutation (same shape, live $values read).
const mutValObj = { a: 1, b: 2, c: 3 };
emit('forin-mut-val', normalizeLike({ tag: 'div', props: {} }, mutValObj, (o, k) => {
    if (k === 'a') o.b = 42;
}));

// Mid-loop property deletion before reading later keys.
const delObj = { a: 1, b: 2, c: 3 };
emit('forin-delete', normalizeLike({ tag: 'div', props: {} }, delObj, (o, k) => {
    if (k === 'a') delete o.b;
}));

// Mid-loop self-deletion before reading input[prop] on the SAME iteration!
const selfDelProto = { b: 'from-proto' };
const selfDelObj = Object.create(selfDelProto);
selfDelObj.a = 1;
selfDelObj.b = 2;
emit('forin-self-delete', normalizeLike({ tag: 'div', props: {} }, selfDelObj, (o, k) => {
    if (k === 'b') delete o.b;
}));

// Mid-loop data->getter conversion BEFORE input[prop] runs on the SAME iteration!
let getterCalls = 0;
const getterObj = { a: 1, b: 2, c: 3 };
emit('forin-to-getter', normalizeLike({ tag: 'div', props: {} }, getterObj, (o, k) => {
    if (k === 'b') {
        Object.defineProperty(o, 'b', {
            configurable: true,
            enumerable: true,
            get() {
                getterCalls++;
                return 'G:' + this.c;
            },
        });
    }
}));
emit('forin-getter-calls', getterCalls);

// Mid-loop dictionary transition.
const dictForIn = { a: 1, b: 2, c: 3 };
emit('forin-to-dict', normalizeLike({ tag: 'div', props: {} }, dictForIn, (o, k) => {
    if (k === 'a') {
        for (let i = 0; i < 96; i++) o['extra' + i] = i;
        o.b = 99;
    }
}));

// Non-enumerable property + inherited enumerable property.
const protoBase = { inherited: 'P' };
const nonEnumObj = Object.create(protoBase);
nonEnumObj.a = 1;
Object.defineProperty(nonEnumObj, 'secret', { value: 777, enumerable: false });
nonEnumObj.b = 2;
emit('forin-nonenum-proto', normalizeLike({ tag: 'div', props: {} }, nonEnumObj, null));

// Integer-indexed keys (reordered vs insertion order).
emit('forin-int-keys', normalizeLike({ tag: 'div', props: {} }, { z: 1, 2: 'two', 0: 'zero', a: 2 }, null));

// Reassigned key local (must NOT use cursor slot after reassignment).
function reassignedKeyLoop(obj) {
    let acc = '';
    for (let k in obj) {
        if (k === 'a') k = 'b';
        acc += k + '=' + obj[k] + ';';
    }
    return acc;
}
for (let i = 0; i < 60; i++) reassignedKeyLoop({ a: 1, b: 2 });
emit('forin-reassigned-key', reassignedKeyLoop({ a: 10, b: 20, c: 30 }));

// --- 2. Bimorphic & 4-way PIC reads + multi-read receiver hoisting ---
function wideSink(a, b, c, d, e, f, g, h) {
    return [a, b, c, d, e, f, g, h].join(',');
}

// Small function with 4-way polymorphic reads + consecutive multi-read hoisting
// into a wide (>5 args) call (React Flight eM/eT shape).
function readTaskPoly(t, flag) {
    return wideSink(
        flag,
        t.model,
        t.keyPath,
        t.implicitSlot,
        t.formatContext,
        t.status,
        t.id,
        t.missing,
    );
}

const s1 = { model: 'm1', keyPath: 'k1', implicitSlot: 1, formatContext: 'f1', status: 'ok', id: 1 };
const s2 = { extra: 0, model: 'm2', keyPath: 'k2', implicitSlot: 2, formatContext: 'f2', status: 'ok', id: 2 };
const s3 = { a: 0, b: 1, model: 'm3', keyPath: 'k3', implicitSlot: 3, formatContext: 'f3', status: 'ok', id: 3 };
const s4 = { x: 0, y: 1, z: 2, model: 'm4', keyPath: 'k4', implicitSlot: 4, formatContext: 'f4', status: 'ok', id: 4 };
const s5 = { q: 9, w: 8, e: 7, r: 6, model: 'm5', keyPath: 'k5', implicitSlot: 5, formatContext: 'f5', status: 'ok', id: 5 };

for (let i = 0; i < 120; i++) {
    const pick = i % 4 === 0 ? s1 : i % 4 === 1 ? s2 : i % 4 === 2 ? s3 : s4;
    readTaskPoly(pick, i & 1);
}
emit('poly-s1', readTaskPoly(s1, 0));
emit('poly-s2', readTaskPoly(s2, 1));
emit('poly-s3', readTaskPoly(s3, 0));
emit('poly-s4', readTaskPoly(s4, 1));
emit('poly-s5', readTaskPoly(s5, 0));

// Large function (> INLINE_CALLER_SIZE) with bimorphic loop reads.
function largeBimorphicLoop(items, flags) {
    let sum = 0;
    for (let i = 0; i < items.length; i++) {
        const it = items[i];
        sum += it.a + it.b;
        if (it.c) sum += it.c;
    }
    let pad = 0;
    if (flags === 1) pad += items.length + 1;
    else if (flags === 2) pad += items.length + 2;
    else if (flags === 3) pad += items.length + 3;
    else if (flags === 4) pad += items.length + 4;
    else if (flags === 5) pad += items.length + 5;
    else if (flags === 6) pad += items.length + 6;
    else if (flags === 7) pad += items.length + 7;
    else if (flags === 8) pad += items.length + 8;
    else if (flags === 9) pad += items.length + 9;
    else if (flags === 10) pad += items.length + 10;
    else if (flags === 11) pad += items.length + 11;
    else if (flags === 12) pad += items.length + 12;
    else if (flags === 13) pad += items.length + 13;
    else if (flags === 14) pad += items.length + 14;
    else if (flags === 15) pad += items.length + 15;
    else if (flags === 16) pad += items.length + 16;
    return sum + pad;
}

const biList = [
    { a: 1, b: 2 },
    { tag: 'x', a: 10, b: 20, c: 3 },
    { a: 4, b: 5 },
    { tag: 'y', a: 30, b: 40, c: 7 },
];
for (let i = 0; i < 80; i++) largeBimorphicLoop(biList, 0);
emit('large-bi', largeBimorphicLoop(biList, 0));

// Getter on bimorphic site must still fire.
let biGets = 0;
const biGetterItem = {
    tag: 'g',
    get a() { biGets++; return 100; },
    b: 5,
    c: 1,
};
emit('large-bi-getter', largeBimorphicLoop([biList[0], biGetterItem], 0) + '/' + biGets);

// --- 3. Boolean producer truthiness elision ---
class Base {}
class Sub extends Base {}
const CustomCtor = {
    [Symbol.hasInstance](x) {
        return x && x.magic === 7;
    },
};

function checkBooleans(val, obj, dynKey, delTarget, delKey) {
    let bits = 0;
    if (val instanceof Base) bits |= 1;
    if (!(val instanceof Sub)) bits |= 2;
    if (val instanceof CustomCtor) bits |= 4;
    if (dynKey in obj) bits |= 8;
    if (!('absent' in obj)) bits |= 16;
    if ('present' in obj) bits |= 32;
    const b1 = Boolean(val instanceof Base);
    const b2 = !!(dynKey in obj);
    const delOk = delete delTarget[delKey];
    if (delOk) bits |= 64;
    if (!delOk) bits |= 128;
    return [bits, b1, b2, typeof b1, typeof delOk].join('|');
}

for (let i = 0; i < 80; i++) {
    const tmp = { x: 1 };
    checkBooleans(new Sub(), { present: 1, k: 2 }, 'k', tmp, 'x');
}
const del1 = { gone: 1 };
emit('bool-sub', checkBooleans(new Sub(), { present: 1, dyn: 2 }, 'dyn', del1, 'gone') + '|has=' + ('gone' in del1));
const del2 = { gone: 1 };
emit('bool-custom', checkBooleans({ magic: 7 }, { present: 0 }, 'missing', del2, 'gone'));

// Proxy has & deleteProperty traps with truthy/falsy non-boolean trap returns.
const proxyLog = [];
const pHas = new Proxy({ a: 1 }, {
    has(t, k) {
        proxyLog.push('has:' + String(k));
        return k === 'yes' ? 'truthy' : 0;
    },
    deleteProperty(t, k) {
        proxyLog.push('del:' + String(k));
        return k === 'ok' ? 1 : '';
    },
});
function checkProxyBooleans(p, k1, k2) {
    const h = (k1 in p) ? 'T' : 'F';
    let d;
    try {
        d = (delete p[k2]) ? 'D1' : 'D0';
    } catch (e) {
        d = e.constructor.name;
    }
    return h + ',' + d;
}
emit('bool-proxy-1', checkProxyBooleans(pHas, 'yes', 'ok'));
emit('bool-proxy-2', checkProxyBooleans(pHas, 'no', 'nope'));
emit('bool-proxy-log', proxyLog.join(';'));
