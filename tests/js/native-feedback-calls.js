// Hot calls through a parameter or a computed key whose callee was always one
// built-in. A promoted site may call that built-in directly. Every other
// callee, receiver and operand must behave as through the ordinary call.
const show = (...values) => print(values.join(" "));
function call0(f) { return f(); }
function call1(f, x) { return f(x); }
function call2(f, x, y) { return f(x, y); }
function method0(o, k) { return o[k](); }
function method1(o, k, x) { return o[k](x); }
function method2(o, k, x, y) { return o[k](x, y); }
function number(f, x) { return f(x) + 1; }
// One caller per built-in: a site that sees two targets is not specialized.
function boolean(f, x) { return f(x); }
function find(o, k, x) { return o[k](x); }
function reduce(o, k, f, x) { return o[k](f, x); }
function filter(o, k, x) { return o[k](x); }
function values(f, x) { return f(x); }
function get(f, x, y) { return f(x, y); }
function replace(o, k, x, y) { return o[k](x, y); }
function exec(o, k, x) { return o[k](x); }
function sloppy(o, k, x) { return o[k](x); }
function ordered(o, k, x) { return o[k](x()); }
function own(f, x) { return f(x); }
function caught(o, k, x) { try { return o[k](x); } catch (e) { return e.name; } }
async function resumed(f, x) { await null; return f(x); }

const list = [1, 2, 3, 4];
const pair = { a: 1, b: 2 };
const even = x => x % 2 === 0;
const sum = (a, b) => a + b;
const box = { find: list.find };
let total = 0;
for (let i = 0; i < 2000; i++) {
    if (boolean(Boolean, i & 1) !== !!(i & 1)) throw Error("boolean");
    total += number(Math.clz32, i);
    total += find(list, "find", even) + reduce(list, "reduce", sum, 1);
    total += filter(list, "filter", even).length + values(Object.values, pair).length;
    total += get(Reflect.get, pair, "a") + replace("abab", "replace", "a", "cc").length;
    total += exec(/b+/, "exec", "abbb")[0].length;
    total += ordered(list, "join", () => "-").length + own(String, i).length;
    if (caught(list, "find", even) !== 2) throw Error("caught");
    call0(Object); call1(Object.keys, pair); call2(Object.is, 1, 1);
    method0("Ab", "toLowerCase"); method1(list, "includes", 2); method2("abc", "padStart", 5, "x");
    sloppy(list, "slice", 1);
}
show(total);

// Replaced callees: receiver, argument count and evaluation order.
const seen = [];
const other = {
    join(x) { "use strict"; seen.push(this === other, arguments.length, x); return "other"; },
};
show(ordered(other, "join", () => { seen.push("argument"); other.join = null; return 7; }), seen.join());
// The CLI runs this as a strict module and supplies a sloppy callback.
// Script regressions can declare it here without a dynamic compiler.
const isGlobal = typeof makeSloppy === "function" ? makeSloppy() :
    function () { return this === globalThis; };
show(boolean(x => typeof x, 1), boolean(function () { "use strict"; return this === undefined; }, 1));
show(sloppy({ slice() { return typeof this; } }, "slice", 1), own(isGlobal, 1));

// The same built-in with missing, primitive, foreign and proxied receivers.
function attempt(f) { try { return String(f()); } catch (e) { return e.name; } }
show(attempt(() => call1(list.find, even)), attempt(() => find({ length: 2, 0: 4, find: list.find }, "find", even)));
show(attempt(() => find(box, "find", even)), attempt(() => find(new Proxy(list, {}), "find", even)));
String.prototype.find = list.find;
show(attempt(() => find("1234", "find", x => x > 2)));
delete String.prototype.find;

// Operand conversion, exceptions and handlers.
const log = [];
const odd = { valueOf() { log.push("valueOf"); return 8; } };
show(number(Math.clz32, odd), number(Math.clz32, "16"), log.join());
show(attempt(() => number(Math.clz32, 1n)), attempt(() => number(Math.clz32, Symbol())));
show(attempt(() => values(Object.values, null)), attempt(() => get(Reflect.get, 1, "a")));
show(caught(list, "find", () => { throw RangeError("x"); }), caught(list, "find", null), caught(list, "missing", even));
show(caught(list, "find", even), attempt(() => boolean(null, 1)), attempt(() => boolean({}, 1)));

// Not the built-in itself: bound, proxied, a class.
show(boolean(Boolean.bind(null, 0), 1), boolean(new Proxy(Boolean, {}), 1), attempt(() => boolean(class {}, 1)));

// A callback that promotes, reenters or recurses through the same site.
show(reduce(list, "reduce", (a, b) => a + reduce([b, b], "reduce", sum, 0), 0));
function deep() { return find(list, "find", deep); }
show(attempt(deep), find(list, "find", even));

// The strictness of a sloppy callback is its own.
show(filter([1], "filter", isGlobal).length,
    filter([1], "filter", function () { "use strict"; return this === undefined; }).length);

(async () => {
    for (let i = 0; i < 300; i++) if (await resumed(Boolean, i) !== !!i) throw Error("resumed");
    show(await resumed(Boolean, ""), await resumed(x => x + 1, 1));
})();
