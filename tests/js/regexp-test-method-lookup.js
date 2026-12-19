// A local subject can use the protected RegExp method path. Lookups, conversion,
// overwritten methods and their side effects must still happen in source order.
function check(ok, what) {
    if (!ok) throw new Error(what);
}
function matches(re, subject) {
    return re.test(subject);
}
const rx = /["&<]/;
for (let i = 0; i < 100; i++) {
    check(!matches(rx, 'example' + i), 'plain');
    check(matches(rx, 'example' + i + '&'), 'dynamic');
    check(matches(rx, 'π<雪'), 'wide');
    check(!matches(rx, '🇨🇦'), 'surrogates');
}
const test = RegExp.prototype.test;
const exec = RegExp.prototype.exec;
RegExp.prototype.test = function (s) {
    return this === rx && s === 'plain' ? 'patched' : false;
};
check(matches(rx, 'plain') === 'patched', 'live test slot');
RegExp.prototype.test = test;
RegExp.prototype.exec = () => null;
check(!matches(rx, '"'), 'live exec slot');
RegExp.prototype.exec = exec;
check(matches(rx, '"'), 'restored');
let calls = 0;
rx.lastIndex = { valueOf() { calls++; return 0; } };
check(!matches(rx, 'plain') && calls === 1, 'index conversion');
rx.lastIndex = 0;
Object.defineProperty(rx, 'test', { configurable: true, get() {
    calls++;
    return function (s) { return this === rx && s === 'plain' ? 17 : 0; };
} });
check(matches(rx, 'plain') === 17 && calls === 2, 'own test getter');
delete rx.test;
check(matches(rx, 'this & that'), 'deletion');
const globalRx = /[a]/g;
check(matches(globalRx, 'aa') && globalRx.lastIndex === 1, 'stateful regexp');
check(matches(globalRx, 'aa') && globalRx.lastIndex === 2, 'stateful regexp repeated');
let observed = '';
const receiver = { get test() {
    observed += 'lookup';
    return function (x) { observed += 'call'; return x; };
} };
function effectful(r) {
    return r.test(observed += 'argument');
}
check(effectful(receiver) === 'lookupargument' && observed === 'lookupargumentcall', 'argument order');
function captured() {
    let value = 'before';
    const obj = { get test() { value = 'after'; return x => x; } };
    return obj.test(value);
}
check(captured() === 'after', 'captured argument');
let reads = 0;
const proto = Object.getOwnPropertyDescriptor(RegExp.prototype, 'test');
Object.defineProperty(RegExp.prototype, 'test', {
    configurable: true,
    get() { reads++; return test; }
});
check(matches(/[x]/, 'x') && reads === 1, 'prototype getter');
Object.defineProperty(RegExp.prototype, 'test', proto);
console.log('regexp lookup ok');
