// Fresh local, own-property copy, then a trailing named assignment.
function eq(actual, expected) {
    if (!Object.is(actual, expected)) throw Error(actual + ' !== ' + expected);
}

function append(src, val) {
    var k = 'none';
    var out = {};
    for (k in src) out[k] = src[k];
    out.last = val;
    return [out, k];
}

function project(src, tail) {
    "use strict";
    var k = 'none', removed = 'absent';
    var out = {};
    for (k in src)
        if (k === 'remove') removed = src[k];
        else out[k] = src[k];
    if (arguments.length > 1)
        out.last = arguments.length > 2 ? Array.prototype.slice.call(arguments, 1) : tail;
    return [out, k, removed];
}

function observeLength(src, tail, install) {
    "use strict";
    if (install) install(arguments);
    var k;
    var out = {};
    for (k in src) out[k] = src[k];
    if (arguments.length > 1) out.last = tail;
    return out;
}

function conditional(src, flag, value) {
    var out = {}, k;
    for (k in src) out[k] = src[k];
    if (flag) out.last = value;
    return out;
}

function dependent(src) {
    var out = {}, k;
    for (k in src) out[k] = src[k];
    out.last = k;
    return out;
}

function warm() {
    var symbol = Symbol('ignored'), ref = {};
    var src = { a: ref, b: 2, c: 3 };
    src[symbol] = 17;
    for (let i = 0; i < 32; i++) {
        src.c = i;
        var pair = append(src, i + 1);
        eq(pair[1], 'c');
        eq(pair[0].a, ref);
        eq(pair[0][symbol], undefined);
        eq(pair[0].last, i + 1);
        eq(Object.keys(pair[0]).join(), 'a,b,c,last');
        pair[0].c = 42;
        eq(src.c, i);
        var one = append({ only: i }, ref);
        eq(one[0].only, i);
        eq(one[0].last, ref);
        eq(one[1], 'only');
        var all = project({ remove: i }, ref);
        eq(all[1], 'remove');
        eq(all[2], i);
        eq(Object.keys(all[0]).join(), 'last');
        eq(all[0].last, ref);
        var some = project({ a: 1, remove: i, b: 3 }, 4);
        eq(some[1], 'b');
        eq(some[2], i);
        eq(Object.keys(some[0]).join(), 'a,b,last');
        eq(project({ a: 1, b: i }, 2)[0].last, 2);
        eq(project({ a: 1 })[0].last, undefined);
        eq(observeLength({ only: 1 }, i).last, i);
        eq(project(null, i)[0].last, i);
        eq(project(undefined, i)[1], 'none');
        eq(append(null, i)[1], 'none');
        eq(append(undefined, i)[0].last, i);
        eq(conditional({ x: 1 }, false, i).last, undefined);
        eq(conditional({ x: 1 }, true, i).last, i);
    }
    eq(project({ a: 1 }, 3, 4)[0].last.join(), '3,4');
    var overlap = append({ first: 1, last: 2, extra: 3 }, 7)[0];
    eq(Object.keys(overlap).join(), 'first,last,extra');
    eq(overlap.last, 7);
    eq(dependent({ x: 1, y: 2 }).last, 'y');
    eq(Object.keys(append({ a: 1, 5: 2, 2: 3 }, 4)[0]).join(), '2,5,a,last');
}
warm();

function changed() {
    var trace = '';
    var src = { get a() { trace += 'a'; delete this.b; return 7; }, b: 2 };
    var dst = append(src, 8);
    eq(trace, 'a');
    eq(dst[1], 'a');
    eq(dst[0].a, 7);
    eq(dst[0].last, 8);
    var observed = new Proxy({ x: 3 }, {
        get(target, key) { trace += key; return target[key]; }
    });
    eq(append(observed, 4)[0].x, 3);
    eq(trace, 'ax');
    var log = '';
    var getter = { get first() { log += 'read '; return 1; } };
    var skipped = observeLength(getter, 17, args => {
        Object.defineProperty(args, 'length', {
            get() { log += 'length'; return 1; }
        });
    });
    eq(log, 'read length');
    eq(skipped.last, undefined);
    var proto = { mark: 41 };
    var special = append({ ['__proto__']: proto, b: 9 }, 8)[0];
    eq(Object.getPrototypeOf(special), proto);
    eq(Object.hasOwn(special, '__proto__'), false);
    eq(special.b, 9);
    eq(special.last, 8);
    var value = { x: 1 };
    for (let i = 0; i < 8; i++) append(value, i);
    Object.defineProperty(Object.prototype, 'last', {
        configurable: true, set(v) { trace += v; this.seen = v; }
    });
    try {
        eq(append(value, 5)[0].seen, 5);
        eq(append(null, 6)[0].seen, 6);
        eq(trace, 'ax56');
    } finally {
        delete Object.prototype.last;
    }
    eq(append(value, 7)[0].last, 7);
    Object.defineProperty(Object.prototype, 'inherited', {
        enumerable: true, configurable: true, writable: true, value: 9
    });
    try {
        var inherited = append(value, 10);
        eq(inherited[1], 'inherited');
        eq(Object.keys(inherited[0]).join(), 'x,inherited,last');
    } finally {
        delete Object.prototype.inherited;
    }
    eq(append(value, 11)[1], 'x');
}
changed();
console.log('fresh copy append ok');
