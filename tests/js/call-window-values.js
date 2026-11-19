// A callback sees its own closure and the actual receiver on every iteration.
function invoke(f, x) { return f(x); }
function make(value) { return function () { return value; }; }
const closures = [make(3), make(7)];
let results = [];
for (let i = 0; i < 100; ++i) results[i & 1] = invoke(closures[i & 1], i);
console.log(results.join(','));

function defaults(x = 7, y = false) { return [x, y]; }
const echo = x => x;
function collect(...args) { return args; }
function range(a, ...items) { return items.length; }
function computed(a = echo(4), ...items) { return [a, items.length]; }
let initCalls = 0;
function effect(a = ++initCalls, ...items) { return items.length; }
function copies(x) {
    return collect(x, x, ++x, x, x, x).join(',');
}
console.log(defaults().join(','), defaults(0, true).join(','));
console.log(range(), range(1), range(1, 2, 3, 4), computed().join(','));
console.log(effect(), effect(0, 1, 2), initCalls, copies(4));

// Keep the pre-call reference, rechecking the property after the RHS.
// A setter can reenter this site, or replace a writable property entirely.
var output = 0;
function assign(f) { output = f(3); }
for (let i = 0; i < 100; i++) assign(echo);
let seen = [];
assign(function () {
    Object.defineProperty(globalThis, 'separate', {configurable: true, set(v) { seen.push(v); }});
    return 12;
});
function write(f) { separate = f(); }
write(() => 1);
Object.defineProperty(globalThis, 'separate', {configurable: true, writable: true, value: 8});
for (let i = 0; i < 100; i++) write(() => i);
write(function () {
    write(() => 21);
    Object.defineProperty(globalThis, 'separate', {configurable: true, set(v) { seen.push(v); }});
    return 22;
});
console.log(output, seen.join(','));
