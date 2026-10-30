// Global var bindings live on the global object, and ordinary property reads
// and writes skip generic dispatch; both must keep the general semantics.
function check(value, label) { if (!value) throw new Error(label); }

var counter = 1;
function readCounter() { return counter; }
function writeCounter(value) { counter = value; }
check(readCounter() === 1, 'global var read');
globalThis.counter = 2;
check(readCounter() === 2 && counter === 2, 'global object write is visible through the binding');
writeCounter(3);
check(globalThis.counter === 3, 'binding write is visible on the global object');
check(!delete globalThis.counter && readCounter() === 3, 'var binding is not deletable');

Object.defineProperty(globalThis, 'counter', { writable: false });
writeCounter(4);
check(readCounter() === 3, 'read-only global binding ignores sloppy writes');
var strictRejected = false;
try { (function () { 'use strict'; counter = 5; })(); } catch (error) { strictRejected = error instanceof TypeError; }
check(strictRejected && counter === 3, 'read-only global binding rejects strict writes');

var getterReceiver;
Object.defineProperty(globalThis, 'computed', {
    get: function () { getterReceiver = this; return 7; },
    set: function (value) { getterReceiver = value; },
    configurable: true
});
function readComputed() { return computed; }
check(readComputed() === 7 && getterReceiver === globalThis, 'global accessor receives the global object');
(function () { computed = 'set'; })();
check(getterReceiver === 'set', 'global setter runs for an identifier write');
delete globalThis.computed;
var missing = false;
try { readComputed(); } catch (error) { missing = error instanceof ReferenceError; }
check(missing, 'deleted configurable global is unresolvable');

Object.prototype.inheritedGlobal = 'from prototype';
function readInherited() { return inheritedGlobal; }
check(readInherited() === 'from prototype', 'identifier resolves through the global prototype');
delete Object.prototype.inheritedGlobal;

function Base() {}
Base.prototype.method = function () { return this.tag; };
Object.defineProperty(Base.prototype, 'getter', { get: function () { return this.tag + '!'; } });
Object.defineProperty(Base.prototype, 'fixed', { value: 'fixed', writable: false });
var setterLog = [];
Object.defineProperty(Base.prototype, 'stored', { set: function (value) { setterLog.push(this.tag + value); } });
function Derived(tag) { this.tag = tag; }
Derived.prototype = Object.create(Base.prototype);
var instance = new Derived('d');
check(instance.method() === 'd', 'inherited method receives the receiver');
check(instance.getter === 'd!', 'inherited getter receives the receiver');
instance.fixed = 'changed';
check(instance.fixed === 'fixed' && !instance.hasOwnProperty('fixed'), 'inherited read-only property blocks sloppy assignment');
instance.stored = 1;
check(setterLog.join() === 'd1' && !instance.hasOwnProperty('stored'), 'inherited setter runs instead of defining');
instance.fresh = 2;
check(instance.hasOwnProperty('fresh') && instance.fresh === 2, 'new own property is defined');
Object.preventExtensions(instance);
instance.another = 3;
check(!instance.hasOwnProperty('another'), 'non-extensible object rejects new properties');

var proxyLog = [];
var proxy = new Proxy({ viaProxy: 'target' }, {
    get: function (target, key, receiver) { proxyLog.push(String(key)); return key === 'viaProxy' ? receiver.tag : target[key]; },
    set: function (target, key, value, receiver) { proxyLog.push('set ' + String(key)); return true; }
});
var behindProxy = Object.create(proxy);
Object.defineProperty(behindProxy, 'tag', { value: 'outer' });
check(behindProxy.viaProxy === 'outer', 'Proxy in the prototype chain receives the original receiver');
behindProxy.created = 1;
check(proxyLog.indexOf('set created') >= 0 && !behindProxy.hasOwnProperty('created'), 'Proxy in the chain handles [[Set]]');

var wrapper = Object.create(new String('ab'));
check(wrapper[1] === 'b' && wrapper.length === 2, 'string wrapper prototype keeps its exotic properties');
var bytes = Object.create(new Uint8Array([5, 6]));
check(bytes.BYTES_PER_ELEMENT === 1, 'Uint8Array prototype reads continue through its chain');

function named(a, b) { return a + b; }
named.extra = 'own';
check(named.extra === 'own' && named.length === 2, 'function own properties');
check(named.call(null, 1, 2) === 3 && named.apply(null, [2, 3]) === 5, 'inherited function methods');
check(typeof named.prototype === 'object' && named.prototype.constructor === named, 'lazy function prototype');
function Shape() {}
Shape.create = function () { return new Shape(); };
check(Shape.create() instanceof Shape, 'static method on a constructor');

print('global and property fast paths ok');
