function check(value, message) { if (!value) throw new Error(message); }
class Parent {
    constructor(x) { this.x = x; this.target = new.target; }
}
function first(seed) {
    var A = class extends Parent { read() { return seed + this.x; } };
    var Empty = class {};
    return [A, Empty];
}
function second(seed) {
    var B = class extends Parent { read() { return seed - this.x; } };
    var Other = class {};
    return [B, Other];
}
function privateFirst(seed) {
    var P = class { #value = seed; read() { return this.#value; } };
    return P;
}
function privateSecond(seed) {
    var Q = class { #value = seed + 1; read() { return this.#value; } };
    return Q;
}
var saved = first(10), old = new saved[0](3);
for (var i = 0; i < 5; i++) {
    var a = first(i), b = second(i + 10);
    var x = new a[0](2), y = new b[0](3);
    check(x.read() === i + 2 && y.read() === i + 7, 'distinct captured environments');
    check(x.target === a[0] && y.target === b[0], 'actual current constructor');
    check(a[0] !== b[0] && a[1] !== b[1] && a[1].prototype !== b[1].prototype, 'constructor identity');
    check(a[0].name === 'A' && b[0].name === 'B' && a[1].name === 'Empty' && b[1].name === 'Other', 'names');
    check(a[0].length === 0 && a[1].length === 0, 'implicit arity');
    check(a[0].toString().indexOf('class extends Parent') === 0 && a[1].toString() === 'class {}', 'independent source descriptors');
    var reflected = Reflect.construct(a[0], [9], b[0]);
    check(reflected.target === b[0] && Object.getPrototypeOf(reflected) === b[0].prototype, 'reflect new.target');
    var A = privateFirst(i), B = privateSecond(i + 10);
    check(new A().read() === i && new B().read() === i + 11, 'private initializer hooks keep plain indices');
    var callError = false;
    try { a[0](); } catch (e) { callError = e instanceof TypeError; }
    check(callError, 'construct only');
}
check(old.read() === 13 && old.target === saved[0], 'old constructors after tier-up');
var changed = first(1)[0];
class Replacement { constructor(x) { this.x = x + 100; this.target = new.target; } }
Object.setPrototypeOf(changed, Replacement);
var value = new changed(2);
check(value.x === 102 && value.target === changed, 'super constructor follows actual Function');
print('tier0 shared implicit constructors ok');
