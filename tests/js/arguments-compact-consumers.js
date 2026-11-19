function sliceArgs() { return Array.prototype.slice.call(arguments); }
function sliceTail() { return [].slice.call(arguments, 1); }
function copyFrom() { return Array.from(arguments); }
function spread() { return [0, ...arguments, 9]; }
function count() { return arguments.length; }
function second() { return arguments[1]; }
function strictSecond() { "use strict"; return arguments[1]; }
function pass() { return ((v) => v)(arguments); }
function sum(a, b) { return a * 10 + b; }
function applyNull() { return sum.apply(null, arguments); }
function applyThis() { return sum.apply(this, arguments); }
function concat() { return Array.prototype.concat.apply([], arguments); }
function log(value) { console.log(JSON.stringify(value)); }

log([count(), count(1, 2, 3), second(1, undefined), strictSecond(4, 7)]);
log([sliceArgs(), sliceArgs(1, undefined, 3), sliceTail(1, 2, 3), copyFrom(1, 2), spread(1, 2)]);
log([applyNull(1, 2), applyThis(3, 4), concat([1], 2, [3])]);
let saved = pass(1, 2);
saved[0] = 3;
log([saved.length, saved.callee === pass, saved[0], [...saved]]);
function strictPass() { "use strict"; return arguments; }
try { strictPass().callee; } catch (e) { console.log(e.name); }

function mapped(a, b) {
    a = 9;
    const first = Array.prototype.slice.call(arguments);
    arguments[1] = 4;
    const next = Array.from(arguments);
    Object.defineProperty(arguments, '0', {get() { return 8; }});
    delete arguments[1];
    a = 11;
    b = 12;
    return [first, next, a, b, 1 in arguments, [...arguments]];
}
log(mapped(1, 2));
let obj = pass(1, 2);
delete obj[1];
obj[3] = 4;
obj.length = 4;
Object.defineProperty(obj, '0', {get() { obj[2] = 3; return 7; }});
log([Array.prototype.slice.call(obj), Array.from(obj), sum.apply(null, obj)]);
delete obj.length;
log(Array.prototype.slice.call(obj));

let receiver;
Object.defineProperty(Object.prototype, '1', {configurable: true, get() {
    receiver = this;
    return 77;
}});
let inherited, localCallee, strictCallee;
try {
    inherited = second(4);
    localCallee = receiver.callee === second && receiver.length === 1 && receiver[0] === 4;
    strictSecond();
    try { receiver.callee; } catch (e) { strictCallee = e.name; }
} finally { delete Object.prototype[1]; }
log([inherited, localCallee, strictCallee]);

obj = pass(1, 2);
obj[Symbol.iterator] = function* () { yield 6; };
log([Array.from(obj), [...obj], Array.prototype.slice.call(obj)]);
const itProto = Object.getPrototypeOf([][Symbol.iterator]());
const next = itProto.next;
let fromPatched, spreadPatched;
try {
    itProto.next = function () { return {done: true}; };
    fromPatched = copyFrom(1, 2);
    spreadPatched = spread(1, 2);
} finally { itProto.next = next; }
log([fromPatched, spreadPatched]);
const originalSlice = Array.prototype.slice, originalCall = Function.prototype.call;
let observedSlice, observedCall;
try {
    Array.prototype.slice = function () { return this.length + 10; };
    observedSlice = sliceArgs(2, 3);
    Array.prototype.slice = originalSlice;
    Function.prototype.call = function (v) { return this === originalSlice && v.callee === sliceArgs; };
    observedCall = sliceArgs(2);
} finally { Array.prototype.slice = originalSlice; Function.prototype.call = originalCall; }
log([observedSlice, observedCall]);
try {
    sum.apply = function (receiver, args) { return [this === sum, receiver, args.callee === applyNull, args.length]; };
    log(applyNull(1, 2));
} finally { delete sum.apply; }
let escaped;
function observer(a,b) { escaped[1] = 9; return b; }
escaped = pass(1, 2);
log([observer.apply(null, escaped), escaped[1]]);

const species = Object.getOwnPropertyDescriptor(Array, Symbol.species);
let sliced;
try {
    Object.defineProperty(Array, Symbol.species, {configurable:true, get() { throw new Error('species'); }});
    sliced = sliceArgs(2, 3);
} finally { Object.defineProperty(Array, Symbol.species, species); }
log(sliced);
function coercion() {
    const args = arguments;
    return Array.prototype.slice.call(args, {valueOf() { delete args[0]; args[1] = 12; return 0; }});
}
log(coercion(1, 2));
// Whole-module builds expose eval only in a linked page.
const byEval = typeof globalThis.eval === 'function'
    ? globalThis.eval("(function(a){ eval('a = 9'); return arguments[0]; })")
    : () => 9;
function byWith() { with ({arguments: {length: 42}}) { return arguments.length; } }
log([byEval(1), byWith(1)]);

function expose(a) {
    a.length = 12;
    a[0] = 19;
    return a;
}
function repeated() {
    const saved = expose(arguments);
    return [arguments.length, arguments[0], saved === arguments];
}
function loopCopy() {
    const v = [];
    for (let n = 0; n < arguments.length; n++) v[n] = arguments[n];
    return v;
}
function readAt() {
    const key = arguments[0];
    return arguments[key];
}
function replaceBinding() {
    arguments = {length: 27};
    return arguments.length;
}
log([repeated(1), loopCopy(1, 3, 5), readAt(2, 4, 6), readAt("length", 2), replaceBinding()]);
function inheritedRead() {
    const missing = arguments[3];
    return [missing, arguments[0], arguments.length, arguments === receiver];
}
Object.defineProperty(Object.prototype, '3', {configurable:true, get() {
    receiver = this;
    this[0] = 7;
    this.length = 11;
    return 19;
}});
let afterGetter;
try { afterGetter = inheritedRead(1, 2); } finally { delete Object.prototype[3]; }
log(afterGetter);
function strictAt(a,b) { "use strict"; b=9; return arguments[a]; }
function shadow(arguments) { return arguments.length; }
function sloppyLength(a,b) { return arguments.length; }
function strictArg(a,b) { "use strict"; return arguments[1]; }
log([strictAt(1,7), shadow([1,2,3]), sloppyLength(7), strictArg(1,2)]);
function strictRecur(n) {
    "use strict";
    const original = arguments;
    if (n === 0) return original[1];
    original[1] = 8;
    return strictRecur(n-1, n);
}
function getUnseen(a,b) { return arguments[1]; }
function namedAlias(a,b) {
    const list = arguments;
    expose(list);
    return [a,b];
}
log([strictRecur(2,6), getUnseen(4,7), namedAlias(2,4)]);
let callDescriptor = Object.getOwnPropertyDescriptor(Function.prototype, "call");
let hits = 0, seenReceiver;
try {
    Object.defineProperty(Function.prototype, "call", {configurable:true, get() {
        hits++; seenReceiver = this; return callDescriptor.value;
    }});
    sliced = sliceArgs(4,8);
} finally { Object.defineProperty(Function.prototype, "call", callDescriptor); }
log([sliced, hits, seenReceiver === Array.prototype.slice]);
function wholeList() { return Array.prototype.slice.call(arguments); }
function forwardWide() { return wholeList.apply(this, arguments); }
function Wide() { this.initialize.apply(this, arguments); }
Wide.prototype.initialize = function (a,b,c,d,e,f,g,h) { this.ends = [d,e,h]; };
log([sliceTail(0,1,2,3,4,5,6,7), forwardWide(0,1,2,3,4,5,6,7), new Wide(0,1,2,3,4,5,6,7).ends]);
function arbitraryBase(base) {
    return function() { return base.prototype.slice.call(arguments); };
}
let gets = [];
const customBase = {get prototype() {
    gets.push("prototype");
    return {get slice() {
        gets.push("slice");
        return {get call() {
            gets.push("call");
            return function(args) { gets.push(args.length); return args[0]; };
        }};
    }};
}};
log([arbitraryBase(customBase)("custom"), gets]);
const sliceDescriptor = Object.getOwnPropertyDescriptor(Array.prototype, "slice");
let emptyReceiver, emptyResult;
try {
    Object.defineProperty(Array.prototype, "slice", {configurable:true, get() {
        emptyReceiver = this; return sliceDescriptor.value;
    }});
    emptyResult = sliceTail("a", "b");
} finally { Object.defineProperty(Array.prototype, "slice", sliceDescriptor); }
log([emptyResult, Array.isArray(emptyReceiver), emptyReceiver.length]);
function throwing() { throw 31; }
function forwardThrow() { return throwing.apply(null, arguments); }
let caught = 0;
for (let i=0; i<1100; i++) {
    try { forwardThrow(1, 2); } catch (e) { if (e === 31) caught++; }
    try { forwardThrow(1, 2, 3, 4, 5); } catch (e) { if (e === 31) caught++; }
}
log(caught);
