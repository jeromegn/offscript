'use strict';
// Exercises cold-stubbed lookup, global-record, store, and large-body helper
// paths across eager and tiered promotion:
// 1. Global object properties, global lexical bindings, TDZ throws, and
//    globalThis accessor/deletion transitions.
// 2. Small and large (> INLINE_CALLER_SIZE) functions with loop reads/stores,
//    monomorphic -> polymorphic -> property-add -> dictionary -> accessor ->
//    frozen -> proxy transitions.
// 3. Large-body localized method & .length reads on Objects, Sets, Maps,
//    WeakMaps, RegExps, Strings, Arrays, and TypedArrays under prototype
//    mutation.

function emit(label, value) {
    console.log(label + ': ' + value);
}

// --- 1. Global records: object property, lexical binding, TDZ, globalThis ---
globalThis.gProp = 10;
function readLateLexical() {
    return lateLexical;
}
let tdzBefore = 'no-throw';
try {
    readLateLexical();
} catch (e) {
    tdzBefore = e.constructor.name;
}
let lateLexical = 40;
const constLexical = 7;

function globalLoop(n) {
    let sum = 0;
    for (let i = 0; i < n; i++) {
        sum += gProp + lateLexical + constLexical;
    }
    return sum;
}

for (let i = 0; i < 60; i++) globalLoop(5);
emit('tdz-before', tdzBefore);
emit('global-warm', globalLoop(3));

lateLexical = 100;
globalThis.gProp = 25;
emit('global-mutated', globalLoop(2));

let gGetterCalls = 0;
Object.defineProperty(globalThis, 'gProp', {
    configurable: true,
    get() {
        gGetterCalls++;
        return 3;
    },
});
emit('global-getter', globalLoop(2) + '@' + gGetterCalls);
delete globalThis.gProp;
globalThis.gProp = 5;
emit('global-restored', globalLoop(2));

// --- 2. Small function: fs_unit_read_at + fs_unit_store_at + cold other_shape ---
function smallUpdate(obj, delta) {
    const prev = obj.v;
    obj.v = prev + delta;
    return obj.v;
}

const sA = { v: 1 };
const sB = { extra: 0, v: 2 };
const sC = { a: 1, b: 2, v: 3 };
for (let i = 0; i < 80; i++) {
    smallUpdate(sA, 1);
}
emit('small-mono', sA.v);
// Secondary shapes hit fs_unit_store_other_shape via cold return_call_ref.
emit('small-poly-b', smallUpdate(sB, 5));
emit('small-poly-c', smallUpdate(sC, 7));
// Add-property transition on a shape without 'v'.
const sAdd = { a: 1 };
sAdd.v = 10;
emit('small-add', smallUpdate(sAdd, 4));

// Frozen object must throw TypeError in strict mode.
const sFrozen = Object.freeze({ v: 99 });
let frozenErr = 'none';
try {
    smallUpdate(sFrozen, 1);
} catch (e) {
    frozenErr = e.constructor.name;
}
emit('small-frozen', frozenErr + ':' + sFrozen.v);

// --- 3. Large function (> INLINE_CALLER_SIZE): compact loop reads/stores +
//        localized reads/stores/methods/.length ---
const tagSet = new Set(['div', 'span']);
const tagMap = new Map([['div', 10], ['span', 20]]);
const tagWeak = new WeakMap();
const reTest = /^d/;

class Box {
    constructor(n) {
        this.n = n;
        this.a = n + 1;
        this.b = n + 2;
        this.c = n + 3;
    }
    scale(k) {
        return this.n * k;
    }
}

function largePipeline(items, box, arr, str, mode, hook) {
    let acc = 0;
    // Loop read + store sites (inline_split_at_compact & inline_store_at_compact).
    for (let i = 0; i < items.length; i++) {
        const it = items[i];
        const cur = it.x;
        it.x = cur + 1;
        acc += it.x + it.y;
    }
    if (hook) hook(box);
    // Localized non-loop reads, stores, methods, and .length in a large body.
    const r1 = box.a;
    const r2 = box.b;
    const r3 = box.c;
    box.n = box.n + 1;
    const m1 = box.scale(2);
    const m2 = tagSet.has(str) ? 1 : 0;
    const m3 = tagMap.get(str) || 0;
    const prevW = tagWeak.get(box) || 0;
    tagWeak.set(box, prevW + 1);
    const m4 = reTest.test(str) ? 1 : 0;
    const m5 = arr.includes(2) ? 1 : 0;
    const m6 = str.startsWith('d') ? 1 : 0;
    const lenSum = arr.length + str.length;

    // Padding branches to stay well above INLINE_CALLER_SIZE (~700 insns).
    let pad = 0;
    if (mode === 1) {
        pad += (box.p1 || 0) + (box.p2 || 0) + (box.p3 || 0) + (box.p4 || 0);
        box.p1 = pad;
    } else if (mode === 2) {
        pad += (box.p5 || 0) + (box.p6 || 0) + (box.p7 || 0) + (box.p8 || 0);
        box.p5 = pad;
    } else if (mode === 3) {
        pad += (box.p9 || 0) + (box.p10 || 0) + (box.p11 || 0) + (box.p12 || 0);
        box.p9 = pad;
    } else if (mode === 4) {
        pad += (box.p13 || 0) + (box.p14 || 0) + (box.p15 || 0) + (box.p16 || 0);
        box.p13 = pad;
    } else if (mode === 5) {
        pad += (box.p17 || 0) + (box.p18 || 0) + (box.p19 || 0) + (box.p20 || 0);
        box.p17 = pad;
    } else if (mode === 6) {
        pad += (box.p21 || 0) + (box.p22 || 0) + (box.p23 || 0) + (box.p24 || 0);
        box.p21 = pad;
    } else if (mode === 7) {
        pad += (box.p25 || 0) + (box.p26 || 0) + (box.p27 || 0) + (box.p28 || 0);
        box.p25 = pad;
    } else if (mode === 8) {
        pad += (box.p29 || 0) + (box.p30 || 0) + (box.p31 || 0) + (box.p32 || 0);
        box.p29 = pad;
    }
    return [
        acc, r1, r2, r3, box.n, m1, m2, m3, tagWeak.get(box), m4, m5, m6, lenSum, pad,
    ].join('|');
}

// Warm up across tier-up.
for (let i = 0; i < 80; i++) {
    largePipeline([{ x: 1, y: 2 }, { x: 3, y: 4 }], new Box(2), [1, 2, 3], 'div', 0, null);
}
emit('large-warm', largePipeline([{ x: 1, y: 2 }, { x: 3, y: 4 }], new Box(5), [1, 2, 3], 'div', 0, null));

// Dictionary items + shape-transitioning hook.
const dictItem = { x: 10, y: 20 };
for (let i = 0; i < 80; i++) dictItem['k' + i] = i;
delete dictItem.k5;
const transBox = new Box(4);
emit('large-dict-trans', largePipeline(
    [dictItem, { z: 9, x: 2, y: 3 }],
    transBox,
    [2, 4],
    'span',
    0,
    (b) => {
        delete b.b;
        b.extra = 99;
        b.b = 77;
    },
));

// Accessor transition in loop item + box.
let loopGet = 0;
let loopSet = 0;
let backingX = 5;
const accItem = { y: 1 };
Object.defineProperty(accItem, 'x', {
    configurable: true,
    get() { loopGet++; return backingX; },
    set(v) { loopSet++; backingX = v * 2; },
});
const accBox = new Box(3);
emit('large-accessor', largePipeline(
    [accItem],
    accBox,
    [1, 2],
    'div',
    0,
    (b) => {
        Object.defineProperty(b, 'a', { configurable: true, get() { return 55; } });
    },
) + '@' + loopGet + ',' + loopSet + ',' + backingX);

// Prototype mutation on Box.prototype.scale, Set.prototype.has, Array.prototype.includes.
const origScale = Box.prototype.scale;
const origHas = Set.prototype.has;
const origInc = Array.prototype.includes;
Box.prototype.scale = function (k) { return this.n * k + 1000; };
Set.prototype.has = function () { return false; };
Array.prototype.includes = function () { return false; };
emit('large-proto-mut', largePipeline([{ x: 1, y: 1 }], new Box(2), [1, 2], 'div', 0, null));
Box.prototype.scale = origScale;
Set.prototype.has = origHas;
Array.prototype.includes = origInc;
emit('large-proto-restored', largePipeline([{ x: 1, y: 1 }], new Box(2), [1, 2], 'div', 0, null));

// Proxy receiver in loop and box.
const proxyLog = [];
const proxyItem = new Proxy({ x: 4, y: 6 }, {
    get(t, k, r) { proxyLog.push('g:' + String(k)); return Reflect.get(t, k, r); },
    set(t, k, v, r) { proxyLog.push('s:' + String(k)); return Reflect.set(t, k, v, r); },
});
emit('large-proxy', largePipeline([proxyItem], new Box(1), [2], 'div', 0, null));
emit('large-proxy-log', proxyLog.join(','));

// Non-Array/String .length (TypedArray and plain object with getter .length).
const u8 = new Uint8Array(6);
const customArr = Object.assign([], { includes() { return true; } });
customArr.length = 5;
emit('large-length-kinds', largePipeline([{ x: 0, y: 0 }], new Box(1), customArr, 'div', 0, null) + ':' + u8.length);
