// A region's reads share one layout guard in promoted code
// (src/lookups/shape_layout.rs, OFFSCRIPT_SHAPE_OPT=1). Whatever replaces the
// layout, the receiver or a value, each read must return what an ordinary
// [[Get]] returns, once and in order. tests/cli.rs runs this tiered.
let log = [];
function same(actual, expected, label) {
    if (actual !== expected) throw new Error(label + ': expected ' + expected + ', got ' + actual);
}

// Reads across branches and pure tests.
function branches(o, flag) {
    let r = o.a;
    if (flag) { r = [r, o.b]; } else { r = [r, o.c]; }
    if (typeof o.d === 'function') return 'function';
    if (o.b === null) return 'null';
    return r + '|' + o.a + '|' + o.b + '|' + o.c + '|' + o.d;
}
function flags(o) {
    if (o.a || !o.b) return false;
    if (o.c) return false;
    return !!o.d;
}
function straight(o) {
    const a = o.a, b = o.b, c = o.c, d = o.d;
    return [a, b, c, d].map(String).join();
}
// Number halves.
function sums(o) { return o.a * 2 + o.b * 3 + o.c * 5 + o.a; }
// Two receivers that may be one object; a miss of either must drop both.
function two(p, q) {
    const a = p.a, x = q.a, b = p.b, y = q.b, c = p.c, z = q.c;
    return [a, x, b, y, c, z].map(String).join();
}
// The receiver local changes between reads.
function moves(o, next) {
    const a = o.a, b = o.b, c = o.c;
    o = next;
    const d = o.a, e = o.b, f = o.c;
    return [a, b, c, d, e, f].map(String).join();
}
// Nothing in the inner loop runs JavaScript; the outer loop's call does.
function loops(o, n, change) {
    let total = 0;
    for (let i = 0; i < n; i++) {
        for (let j = 0; j < 3; j++) { if (o.a > j) total += o.b; else total += o.c; }
        change(o, i);
        total += o.a + o.b + o.c;
    }
    return total;
}
// Another activation sees another layout while this one's guard holds.
function nested(o, inner) {
    const a = o.a, b = o.b, c = o.c;
    const middle = inner ? nested(inner, null) : '';
    return [a, b, c, o.a, o.b, o.c].join() + (inner ? '/' + middle + '/' + [o.a, o.b, o.c].join() : '');
}
// Writes through an alias between reads.
function alias(o, p) {
    const a = o.a, b = o.b;
    p.a = 'new'; p.b = 'newer';
    return [a, b, o.a, o.b, o.c].join();
}
function handler(o) {
    let r = '';
    try { r += o.a; r += o.b; r += o.c; } catch (error) { r += error.message; r += Object.keys(o).length; }
    return r + o.b;
}

const make = (n) => ({ a: n, b: n + 1, c: n + 2, d: n + 3 });
function warm() {
    for (let i = 0; i < 40; i++) {
        const o = make(i);
        same(flags({a: false, b: true, c: null, d: true}), true, 'flags');
        same(branches(o, i & 1), [i, i & 1 ? i + 1 : i + 2] + '|' + [i, i + 1, i + 2, i + 3].join('|'), 'branches');
        same(straight(o), [i, i + 1, i + 2, i + 3].join(), 'straight');
        same(sums(o), 11 * i + 13, 'sums');
        same(two(o, make(i + 1)), [i, i + 1, i + 1, i + 2, i + 2, i + 3].join(), 'two');
        same(moves(o, make(9)), [i, i + 1, i + 2, 9, 10, 11].join(), 'moves');
        same(loops(make(5), 2, () => {}), 72, 'loops');
        same(nested(o, null), [i, i + 1, i + 2, i, i + 1, i + 2].join(), 'nested');
        same(alias(make(i), o), [i, i + 1, i, i + 1, i + 2].join(), 'alias');
        same(handler(make(i)), '' + i + (i + 1) + (i + 2) + (i + 1), 'handler');
    }
}
globalThis.shapeLayoutCases = function () {
    warm(); warm();
    const bits = {a: false, b: true, c: null, d: true};
    for (const value of [true, false, 0, -0, 1, -2, NaN, null, undefined, '', '0', 0n, 1n, {}, []]) {
        bits.a = value;
        same(flags(bits), !value, 'first conditional read');
        bits.a = false;
        bits.b = value;
        same(flags(bits), !!value, 'second conditional read');
        bits.b = true;
    }
    let flagReads = 0;
    same(flags({get a() { flagReads++; return null; }, b: 'x', c: undefined, d: 2}), true, 'slow flags');
    same(flagReads, 1, 'flag getter once');

    // The same names at other slots, more names, and no prototype.
    const other = { d: 'd', c: 'c', b: 'b', a: 'a' };
    same(straight(other), 'a,b,c,d', 'reordered');
    same(branches(other, true), 'a,b|a|b|c|d', 'reordered branches');
    same(straight(make(1)), '1,2,3,4', 'back');
    same(straight(Object.assign(Object.create(null), make(1))), '1,2,3,4', 'null prototype');
    same(straight({ x: 0, ...make(1) }), '1,2,3,4', 'shifted');
    same(two(make(1), other), '1,a,2,b,3,c', 'two layouts');
    same(moves(make(1), other), '1,2,3,a,b,c', 'moved layout');
    same(nested(make(1), other), '1,2,3,1,2,3/a,b,c,a,b,c/1,2,3', 'nested layout');

    // Absent, inherited, undefined and non-Number values.
    same(straight({ a: 1, b: 2, c: 3 }), '1,2,3,undefined', 'absent');
    same(straight(Object.setPrototypeOf({ a: 1 }, make(5))), '1,6,7,8', 'inherited');
    same(straight({ a: undefined, b: null, c: false, d: '' }), 'undefined,null,false,', 'values');
    same(String(sums({ a: '2', b: undefined, c: 1, d: 0 })), 'NaN2', 'mixed sums');
    same(sums({ a: '2', b: true, c: null, d: 0 }), '72', 'converted sums');

    // One object as both receivers, and stores through an alias.
    const one = make(1);
    same(two(one, one), '1,1,2,2,3,3', 'one object');
    same(alias(one, one), '1,2,new,newer,3', 'aliased stores');

    // Own accessors run once per read, with the receiver, in order.
    const accessor = (change) => {
        const o = make(1);
        Object.defineProperty(o, 'b', { configurable: true, enumerable: true, get() { log.push('b'); return change(this); } });
        return o;
    };
    log = [];
    same(straight(accessor((o) => { delete o.c; o.d = 'late'; return 'got'; })), '1,got,undefined,late', 'getter deletes');
    same(log.join(), 'b', 'getter once');
    same(straight(accessor((o) => { Object.defineProperty(o, 'd', { get() { return 'second'; } }); return o.a; })), '1,1,3,second', 'getter redefines');
    // A getter of one receiver changes the other, whose guard held.
    const victim = make(7);
    same(two(accessor(() => { delete victim.b; victim.c = 'moved'; return 'got'; }), victim), '1,7,got,undefined,3,moved', 'other receiver');
    const victim2 = make(7);
    same(two(victim2, accessor(() => { delete victim2.c; victim2.c = 'again'; return 'got'; })), '7,1,8,got,again,3', 'other receiver reversed');
    const thrower = accessor(() => { throw new Error('thrown'); });
    let caught = 0;
    try { straight(thrower); } catch (error) { caught++; same(error.message, 'thrown', 'throw'); }
    same(caught, 1, 'caught');

    // A prototype getter behind an absent own name.
    const proto = { get b() { log.push('proto'); delete this.c; return this.a; } };
    same(straight(Object.setPrototypeOf({ a: 1, c: 3, d: 4 }, proto)), '1,1,undefined,4', 'prototype getter');

    // The layout changes at a call inside the loop.
    same(loops(make(5), 3, (o, i) => { if (i === 0) { delete o.a; o.a = 1; } }), 18 + 14 + 20 + 14 + 20 + 14, 'loop change');
    same(loops(make(5), 2, (o) => { Object.defineProperty(o, 'b', { configurable: true, get: () => 1 }); }), 18 + 13 + 3 + 13, 'loop accessor');

    // Frozen and non-writable data, dictionaries, and other receivers.
    same(straight(Object.freeze(make(1))), '1,2,3,4', 'frozen');
    const wide = make(1);
    for (let i = 0; i < 100; i++) wide['x' + i] = i;
    delete wide.x3;
    same(straight(wide), '1,2,3,4', 'dictionary');
    const array = Object.assign([], make(1));
    same(straight(array), '1,2,3,4', 'array');
    same(straight(Object.assign(function () {}, make(1))), '1,2,3,4', 'function');
    same(straight(5), 'undefined,undefined,undefined,undefined', 'number');
    const gets = [];
    same(straight(new Proxy(make(1), { get(t, k) { gets.push(k); return t[k] * 2; } })), '2,4,6,8', 'proxy');
    same(gets.join(), 'a,b,c,d', 'proxy order');
    for (const nullish of [null, undefined]) {
        let type = '';
        try { straight(nullish); } catch (error) { type = error.constructor.name; }
        same(type, 'TypeError', 'nullish');
    }
    let text = handler(make(1));
    same(text, '1232', 'handler after');

    // The first layout still reads correctly after all of them.
    warm();
    console.log('shape layouts ok');
};
shapeLayoutCases();
