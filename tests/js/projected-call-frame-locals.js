const has = Object.prototype.hasOwnProperty;
function frame(a, b) {
    const before = b === undefined;
    let value = a + (before ? 3 : b);
    return [before, value, has.call({value}, "value")].join("/");
}
function early(a) {
    if (a) return name;
    const name = 17;
    return name;
}
function nested(n, a) {
    const held = a;
    if (n === 0) return held;
    let next = nested(n - 1, a + 1);
    return held + next;
}
function observeThis(a) {
    const saved = this.x;
    return saved + this.x + this.x + a;
}
const callback = frame;
console.log(callback(4), callback(4, 5), callback(8));
console.log(nested(3, 2), observeThis.call({x: 5}, 1));
for (let i = 0; i < 8; i++) early(false);
try { early(true); } catch (e) { console.log(e.name); }
function invoke(f, x) { return f(x); }
const identity = x => x;
function captured(f) {
    const original = f;
    return [invoke(original, 9), f((f = identity, 11)), f(13)].join("/");
}
console.log(captured(x => x + 1));
function localWindow(a, b) {
    let x = a;
    const y = b === undefined ? 3 : b;
    x += y;
    return x;
}
function viaParameter(fn, a, b) { return fn(a, b); }
let total = 0;
for (let i = 0; i < 100; i++) {
    total += localWindow(i, i, 99, 100);
    total += viaParameter(localWindow, i);
}
console.log(total);
