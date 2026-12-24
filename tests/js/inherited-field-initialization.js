'use strict';
function check(condition) {
    if (!condition) throw Error('inherited field initialization');
}

function init(o, n) {
    const previous = o.count;
    o.count = n;
    return previous;
}
const defaults = { count: 3 };
const other = { count: 7 };
const middle = Object.create(defaults);
function fresh(i) {
    if (i % 3 === 0) return { __proto__: middle, a: i };
    if (i % 3 === 1) return { __proto__: other, b: i };
    return { __proto__: defaults, c: i };
}
for (let i = 0; i < 150; i++) {
    const o = fresh(i);
    check(init(o, i) === (i % 3 === 1 ? 7 : 3));
    check(Object.hasOwn(o, 'count') && o.count === i);
}
check(defaults.count === 3 && other.count === 7);
Object.defineProperty(defaults, 'count', { writable: false });
let rejected = false;
try { init(fresh(0), 10); } catch (e) { rejected = e instanceof TypeError; }
check(rejected);
let calls = 0;
Object.defineProperty(defaults, 'count', {
    get() { return 4; },
    set(n) { calls++; this.saved = n; },
});
const x = fresh(0);
check(init(x, 33) === 4 && x.saved === 33 && !Object.hasOwn(x, 'count') && calls === 1);
Object.setPrototypeOf(middle, other);
check(init(fresh(0), 8) === 7);
const closed = Object.preventExtensions(fresh(0));
rejected = false;
try { init(closed, 8); } catch (e) { rejected = e instanceof TypeError; }
check(rejected && !Object.hasOwn(closed, 'count'));
console.log('inherited fields ok');
