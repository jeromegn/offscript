// A builtin observed through an argument or a computed property is only a
// hint. Replacements must see their original receiver and argument once.
function check(f, x) { return f(x); }
function method(o, k, x) { return o[k](x()); }
const holder = { test: Array.isArray };
const array = [];
function arg() { return array; }
for (let i = 0; i < 1024; i++) {
    if (!check(Array.isArray, array) || !method(holder, "test", arg)) throw Error("training");
}
let calls = 0;
holder.test = function(x) { return this === holder && x === array ? 42 : -1; };
const result = method(holder, "test", () => {
    calls++;
    holder.test = null;
    return array;
});
print([result, calls, check(x => x, 123)].join(" "));
print([check(Array.isArray, new Proxy(array, {})), check(Array.isArray, Array.prototype)].join(" "));
const pair = Proxy.revocable([], {});
pair.revoke();
try { check(Array.isArray, pair.proxy); } catch (e) { print(e.name); }
try { check(null, array); } catch (e) { print(e.name); }
