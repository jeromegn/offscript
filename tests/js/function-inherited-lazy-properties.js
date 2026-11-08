function check(value, message) { if (!value) throw new Error(message); }

// Reading inherited names need not create the receiver's own metadata.
// Later reflection and mutation must still expose the complete ordinary map.
function named(a, b) { return this.value + a + b; }
function twin(a, b) {}
var before = Reflect.ownKeys(twin).join('|');
check(named.call({value: 3}, 4, 5) === 12, 'inherited call');
check(named.apply({value: 3}, [4, 5]) === 12, 'inherited apply');
check(named.bind({value: 3}, 4)(5) === 12, 'inherited bind');
check(Reflect.ownKeys(named).join('|') === before, 'own key order');
check(named.length === 2 && named.name === 'named', 'metadata');
check(named.prototype.constructor === named, 'prototype identity');

function fresh() {}
var inherited = Object.create(Function.prototype);
var receiver;
Object.defineProperty(inherited, 'probe', {get: function () { receiver = this; return 17; }});
Object.setPrototypeOf(fresh, inherited);
check(fresh.probe === 17 && receiver === fresh, 'getter receiver');
check(fresh.absent === undefined, 'missing inherited name');
Object.defineProperty(fresh, 'probe', {value: 29, configurable: true});
check(fresh.probe === 29, 'own mutation shadows getter');
delete fresh.probe;
check(fresh.probe === 17 && receiver === fresh, 'deletion reveals getter');

function untouched(a) {}
Object.setPrototypeOf(untouched, inherited);
check(untouched.probe === 17 && receiver === untouched, 'fresh receiver');
check(untouched.length === 1 && untouched.prototype.constructor === untouched, 'late metadata');
var desc = Object.getOwnPropertyDescriptor(untouched, 'length');
check(desc.value === 1 && desc.configurable && !desc.writable && !desc.enumerable, 'descriptor');
Object.defineProperty(untouched, 'call', {value: 42, configurable: true});
check(untouched.call === 42, 'own call shadows prototype');
delete untouched.call;
check(untouched.call === Function.prototype.call, 'call deletion');

var arrow = (x) => x;
Object.setPrototypeOf(arrow, inherited);
check(arrow.probe === 17 && receiver === arrow, 'arrow getter receiver');
check(!Object.prototype.hasOwnProperty.call(arrow, 'prototype'), 'arrow has no prototype');
function* generator() { yield 1; }
Object.setPrototypeOf(generator, inherited);
check(generator.probe === 17 && receiver === generator, 'generator getter receiver');
check(generator.prototype === generator.prototype, 'generator prototype identity');

if (typeof Proxy === 'function') {
    var trapped = function () {};
    var proxy = new Proxy(inherited, {get: function (target, key, recv) {
        check(recv === trapped, 'proxy receiver');
        return key === 'throughProxy' ? 73 : Reflect.get(target, key, recv);
    }});
    Object.setPrototypeOf(trapped, proxy);
    check(trapped.throughProxy === 73, 'proxy prototype');
    check(trapped.probe === 17 && receiver === trapped, 'getter through proxy');
}

// Reuse one named read site before and after the receiver's map exists,
// then after changing the holder and turning its data property into a getter.
function readCall(fn) { return fn.call; }
function cached() {}
check(readCall(cached) === Function.prototype.call, 'first holder hint');
check(readCall(cached) === Function.prototype.call, 'reused holder hint');
Object.defineProperty(cached, 'call', {value: 81, configurable: true});
check(readCall(cached) === 81, 'own property replaces hint');
delete cached.call;
check(readCall(cached) === Function.prototype.call, 'deleted own property');
var alternate = Object.create(Function.prototype);
alternate.call = 93;
Object.setPrototypeOf(cached, alternate);
check(readCall(cached) === 93, 'changed holder');
Object.defineProperty(alternate, 'call', {get: function () { receiver = this; return 107; }});
check(readCall(cached) === 107 && receiver === cached, 'changed holder accessor');
function uncached() {}
Object.setPrototypeOf(uncached, alternate);
check(readCall(uncached) === 107 && receiver === uncached, 'new compact receiver');

// Keep the receiver compact throughout holder mutations and replacement.
function compact() {}
var firstHolder = Object.create(Function.prototype);
firstHolder.call = 117;
Object.setPrototypeOf(compact, firstHolder);
check(readCall(compact) === 117 && readCall(compact) === 117, 'compact holder hint');
firstHolder.call = 129;
check(readCall(compact) === 129, 'compact holder value mutation');
Object.defineProperty(firstHolder, 'call', {get: function () { receiver = this; return 131; }});
check(readCall(compact) === 131 && receiver === compact, 'compact holder accessor');
var nextHolder = Object.create(null);
nextHolder.call = 149;
Object.setPrototypeOf(compact, nextHolder);
check(readCall(compact) === 149, 'compact holder replacement');
check(Reflect.ownKeys(compact).join('|') === before, 'late compact key order');
check(readCall(compact) === 149, 'holder after receiver reflection');

// General computed names and lazy own keys must keep their ordinary behavior.
function dynamic(a, b, c) {}
Object.setPrototypeOf(dynamic, inherited);
check(dynamic['pro' + 'be'] === 17 && receiver === dynamic, 'computed name');
check(dynamic['len' + 'gth'] === 3, 'computed own length');
check(typeof dynamic['proto' + 'type'] === 'object', 'computed own prototype');
// Cached body emission relies on the linked program's early-error checks.
if (typeof globalThis.eval === 'function') {
    var rejectedStrictGenerator = false;
    try { globalThis.eval('"use strict"; function* yield() { yield 3; }'); }
    catch (error) { rejectedStrictGenerator = error.name === 'SyntaxError'; }
    check(rejectedStrictGenerator, 'linked source validates strict generator names');
}

print('function inherited properties passed');
