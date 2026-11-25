function check(actual, expected, description) {
  if (actual !== expected) throw new Error(description + ': ' + actual);
}

function strict(x) { 'use strict'; return this === null ? x : this.base + x; }
function sloppy(x) { return this.valueOf() + x; }
function wide(a, b, c, d, e) {
  'use strict';
  return this.base + a + b + c + d + e + (new.target === undefined ? 0 : 100);
}
let receiver = { base: 11, method: strict, wide };
let arrow = (function () { return x => this.base + x; }).call(receiver);
let calls = 0;
let proxy = new Proxy(strict, {
  apply(target, self, args) {
    check(self, receiver, 'proxy receiver');
    check(args.length, 1, 'proxy arity');
    calls++;
    return Reflect.apply(target, self, args);
  }
});
receiver.proxy = proxy;
for (let i = 0; i < 40; i++) {
  check(receiver.method(i), 11 + i, 'method');
  check(strict.call(null, i), i, 'strict null receiver');
  check(sloppy.call(2, i), 2 + i, 'sloppy primitive receiver');
  check(arrow.call({ base: 100 }, i), 11 + i, 'arrow receiver');
  check(receiver.proxy(i), 11 + i, 'proxy apply');
  check(receiver.wide(1, 2, 3, 4, i), 21 + i, 'wide method');
  check(Reflect.apply(wide, receiver, [1, 2, 3, 4, i]), 21 + i, 'vector apply');
  check(Math.max(i, -1), i, 'native');
}
check(calls, 40, 'proxy calls');

function Constructor(x) {
  check(new.target, Constructor, 'new.target through a bound constructor');
  this.x = x;
}
let Bound = Constructor.bind(receiver, 17);
check(new Bound().x, 17, 'bound constructor');
try {
  receiver.method = null;
  receiver.method(1);
  throw new Error('non-callable method returned');
} catch (error) {
  if (!(error instanceof TypeError)) throw error;
}
