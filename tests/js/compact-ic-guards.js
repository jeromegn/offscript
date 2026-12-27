'use strict';
// Exercises promoted-body compact IC read/store/method guards, pure-region
// shape reuse, dominated plain-object propagation, and logical-chain
// short-circuiting under mid-body mutations, getters, frozen targets, proxies,
// and prototype/collection method replacement.
const log = [];
function emit(label, value) {
    console.log(label + ': ' + value);
}

const allowedTags = new Set(['div', 'span', 'section']);
const cache = new WeakMap();

// Intentionally large enough (> INLINE_CALLER_SIZE) to exercise compact_ic
// dominated plain-object propagation, pure-region shape reuse, same-shape
// store IC, unit-local large method dispatch, and logical-chain flattening.
function processTag(tag, hook, flags) {
    if (!tag.props) {
        tag.props = { base: 1 };
    }
    const isSpecial =
        allowedTags.has(tag.tag) ||
        tag.tag === 'htmlAttrs' ||
        tag.tag === 'bodyAttrs';
    const tagCopy = tag.tag;
    if (hook) hook(tag);
    // Dominated reads/stores after arbitrary JS call (`hook`):
    tag.count = (tag.count || 0) + 1;
    const afterA = tag.a;
    const afterB = tag.b;
    const afterC = tag.c;
    let seen = cache.get(tag);
    if (seen === undefined) {
        seen = 0;
    }
    cache.set(tag, seen + 1);

    let propSummary = '';
    for (const key in tag.props) {
        if (!key) continue;
        if (key.startsWith('x')) {
            propSummary += key + '=' + String(tag.props[key]) + ';';
        }
    }

    // Extra padding branches so the function stays above INLINE_CALLER_SIZE.
    let extra = 0;
    if (flags === 1) {
        extra += (tag.p1 || 0) + (tag.p2 || 0) + (tag.p3 || 0);
    } else if (flags === 2) {
        extra += (tag.p4 || 0) + (tag.p5 || 0) + (tag.p6 || 0);
    } else if (flags === 3) {
        extra += (tag.p7 || 0) + (tag.p8 || 0) + (tag.p9 || 0);
    } else if (flags === 4) {
        extra += (tag.p10 || 0) + (tag.p11 || 0) + (tag.p12 || 0);
    } else if (flags === 5) {
        extra += (tag.p13 || 0) + (tag.p14 || 0) + (tag.p15 || 0);
    } else if (flags === 6) {
        extra += (tag.p16 || 0) + (tag.p17 || 0) + (tag.p18 || 0);
    } else if (flags === 7) {
        extra += (tag.p19 || 0) + (tag.p20 || 0) + (tag.p21 || 0);
    } else if (flags === 8) {
        extra += (tag.p22 || 0) + (tag.p23 || 0) + (tag.p24 || 0);
    }
    return [
        isSpecial,
        tagCopy,
        tag.count,
        afterA,
        afterB,
        afterC,
        cache.get(tag),
        propSummary,
        extra,
    ].join('|');
}

function makeTag(name, n) {
    return {
        tag: name,
        props: { x1: n, y1: n + 1 },
        count: n,
        a: 'a' + n,
        b: 'b' + n,
        c: 'c' + n,
    };
}

// Warm up so processTag promotes to full tier and fills monomorphic cells.
for (let i = 0; i < 60; i++) {
    processTag(makeTag(i % 2 === 0 ? 'div' : 'htmlAttrs', i % 5), null, 0);
}

// 1. Steady-state monomorphic hit.
const warmObj = makeTag('bodyAttrs', 2);
emit('steady1', processTag(warmObj, null, 0));
emit('steady2', processTag(warmObj, null, 0));

// 2. Mid-body shape transition (delete + add property during hook).
const mutObj = makeTag('div', 1);
emit('shape-transition', processTag(mutObj, (o) => {
    delete o.b;
    o.added = 99;
    o.b = 'reborn';
}, 0));

// 3. Mid-body getter conversion on read & setter on store.
let getterHits = 0;
let setterHits = 0;
const accObj = makeTag('span', 3);
emit('getter-setter', processTag(accObj, (o) => {
    Object.defineProperty(o, 'a', {
        configurable: true,
        get() { getterHits++; return 'gotA'; },
    });
    let backed = o.count;
    Object.defineProperty(o, 'count', {
        configurable: true,
        get() { return backed; },
        set(v) { setterHits++; backed = v + 100; },
    });
}, 0));
emit('accessor-counts', getterHits + ',' + setterHits);

// 4. Non-writable / frozen property must throw TypeError in strict mode and
// never overwrite via fast store IC.
const frozenObj = makeTag('div', 4);
Object.freeze(frozenObj);
try {
    emit('frozen', processTag(frozenObj, null, 0));
} catch (e) {
    emit('frozen', e.constructor.name);
}
emit('frozen-count', frozenObj.count);

// 5. Dictionary-mode object.
const dictObj = makeTag('p', 5);
for (let i = 0; i < 80; i++) dictObj['k' + i] = i;
delete dictObj.k7;
emit('dict', processTag(dictObj, null, 0));

// 6. Proxy receiver: every get/set trap must fire in order.
const traps = [];
const proxyTarget = makeTag('div', 6);
const proxy = new Proxy(proxyTarget, {
    get(t, k, r) {
        traps.push('g:' + String(k));
        return Reflect.get(t, k, r);
    },
    set(t, k, v, r) {
        traps.push('s:' + String(k));
        return Reflect.set(t, k, v, r);
    },
});
emit('proxy', processTag(proxy, null, 0));
emit('proxy-traps', traps.join(','));

// 7. Prototype mutation on Set.prototype.has, WeakMap.prototype.get, String.prototype.startsWith.
const origHas = Set.prototype.has;
const origGet = WeakMap.prototype.get;
const origStartsWith = String.prototype.startsWith;
Set.prototype.has = function (v) { return v === 'custom'; };
WeakMap.prototype.get = function () { return 40; };
String.prototype.startsWith = function (p) { return p === 'x' && this === 'y1'; };
emit('patched-protos', processTag(makeTag('custom', 7), null, 0));
Set.prototype.has = origHas;
WeakMap.prototype.get = origGet;
String.prototype.startsWith = origStartsWith;
emit('restored-protos', processTag(makeTag('div', 7), null, 0));

// 8. Flattened logical chains: exact short-circuiting & non-boolean values.
function step(id, val) { log.push(id); return val; }
function testLogical(a, b, c) {
    const rOr = step('o1', a) || step('o2', b) || step('o3', c);
    const rAnd = step('a1', a) && step('a2', b) && step('a3', c);
    const rNull = step('n1', a) ?? step('n2', b) ?? step('n3', c);
    return [rOr, rAnd, rNull].map((v) => String(v)).join(',');
}
for (let i = 0; i < 40; i++) {
    log.length = 0;
    testLogical(0, '', 'last');
}
log.length = 0;
emit('logical-1', testLogical(0, '', 'last') + ' @ ' + log.join(','));
log.length = 0;
emit('logical-2', testLogical('hit', 1, 2) + ' @ ' + log.join(','));
log.length = 0;
emit('logical-3', testLogical(null, undefined, 0) + ' @ ' + log.join(','));
