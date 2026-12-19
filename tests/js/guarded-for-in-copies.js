// The fast loop can consume an ordinary snapshot only after validating
// both receivers. Warm it, then reuse the same sites after invalidation.
function eq(actual, expected) {
    if (!Object.is(actual, expected)) throw Error(actual + ' !== ' + expected);
}

function select(src, out) {
    var k = 'initial', a = 'missing', b = 'missing';
    for (k in src)
        if (k == 'left') a = src[k];
        else if (k == 'right') b = src[k];
        else out[k] = src[k];
    return [out, k, a, b];
}

function plain(src) {
    var out = {};
    for (var k in src) out[k] = src[k];
    return out;
}

function many(src) {
    var out = {}, k, a, b, c, d;
    for (k in src)
        k === 'red' ? a = src[k] :
        k === 'green' ? b = src[k] :
        k === 'blue' ? c = src[k] :
        k === 'gray' ? d = src[k] : out[k] = src[k];
    return [out, k, a, b, c, d];
}

function warm() {
    var value = {}, symbol = Symbol('ignored');
    var src = { first: value, second: 2 };
    src[symbol] = 42;
    for (let i = 0; i < 24; i++) {
        var dst = {};
        var result = select(src, dst);
        eq(result[0], dst);
        eq(result[1], 'second');
        eq(result[2], 'missing');
        eq(dst.first, value);
        eq(dst[symbol], undefined);
        dst.first = 99;
        eq(src.first, value);
        src.second = i;
        eq(plain(src).second, i);
        eq(plain({ only: value }).only, value);
        eq(select(null, {})[1], 'initial');
        eq(select(undefined, {})[1], 'initial');
        eq(select({}, {})[1], 'initial');
        eq(select({ right: i }, {})[3], i);
        var mixed = select({ right: i, keep: value, left: 7, last: i + 1 }, {});
        eq(Object.keys(mixed[0]).join(), 'keep,last');
        eq(mixed[0].keep, value);
        eq(mixed[0].last, i + 1);
        eq(mixed[1], 'last');
        eq(mixed[2], 7);
        eq(mixed[3], i);
        var all = many({ red: 1, blue: 3, kept: i, gray: 4, green: 2 });
        eq(all[0].kept, i);
        eq(all.slice(1).join(), 'green,1,2,3,4');
        eq(Object.keys(plain({ b: 1, 10: 2, 2: 3, a: 4 })).join(), '2,10,b,a');
    }
}
warm();

function effects() {
    var seen = [];
    var src = { first: 1, second: 2 };
    var out = {};
    Object.defineProperty(out, 'first', {
        set(v) { seen.push(v); src.second = 9; }
    });
    eq(select(src, out)[0].second, 9);
    eq(seen.join(), '1');
    var get = { get first() { delete this.second; return 3; }, second: 4 };
    eq(select(get, {})[1], 'first');
    var proxy = new Proxy({ first: 5, second: 6 }, {
        get(obj, key) { seen.push(key); return obj[key]; }
    });
    eq(plain(proxy).first, 5);
    eq(seen.join(), '1,first,second');
    var log = '';
    var target = new Proxy({}, {
        set(obj, key, value) { log += key; obj[key] = value; return true; }
    });
    select(src, target);
    eq(log, 'firstsecond');
    var proto = { inherited: 8 };
    var special = {};
    Object.defineProperty(special, '__proto__', { value: proto, enumerable: true });
    eq(Object.getPrototypeOf(plain(special)), proto);
    eq(plain(Object.create(proto)).inherited, 8);
    eq(plain('ab')[1], 'b');
    eq(select(src, src)[0], src);
    var closed = Object.preventExtensions({});
    select(src, closed);
    eq(Object.keys(closed).length, 0);

    // The watched prototype may gain a setter even if it has no enumerable
    // additions. A setter must run before the next source field is read.
    try {
        Object.defineProperty(Object.prototype, 'first', {
            configurable: true,
            set(v) { src.second = 42; this.copied = v; }
        });
        var copy = plain(src);
        eq(copy.copied, 1);
        eq(copy.second, 42);
        eq(Object.prototype.hasOwnProperty.call(copy, 'first'), false);
        Object.defineProperty(Object.prototype, 'first', {
            value: 17, writable: false, configurable: true
        });
        eq(plain(src).first, 17);
    } finally {
        delete Object.prototype.first;
    }
    try {
        Object.prototype.extra = 7;
        eq(plain(src).extra, 7);
        eq(Object.prototype.hasOwnProperty.call(plain(src), 'extra'), true);
    } finally {
        delete Object.prototype.extra;
    }
    eq(plain(src).first, 1);
}
effects();

function bindingChecks() {
    var source = { a: 1, b: 2 }, target = {}, count = 0;
    for (let key in source) {
        target[key] = source[key];
        count++;
    }
    eq(count, 2);
    try {
        for (let source in source) target[source] = source[source];
        throw 'TDZ did not throw';
    } catch (e) {
        eq(e instanceof ReferenceError, true);
    }
    var key, current = source;
    for (key in current)
        if (key == 'a') current = current[key];
        else target[key] = current[key];
    eq(target.b, undefined);
}
bindingChecks();
warm();
console.log('ok');
