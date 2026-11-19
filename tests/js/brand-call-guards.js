// Methods are read before arguments. Replacing an intrinsic, including from an
// argument expression, affects only calls that have not read their callee.
const key = {}, m = new Map, w = new WeakMap, s = new Set, ws = new WeakSet;
for (const map of [m, w]) {
  map.set(key, 11);
  console.log(map.get(key), map.has({}), map.delete({}));
  const original = map.get;
  Object.defineProperty(map, 'get', {get() { console.log('lookup'); return original; }, configurable:true});
  function argument() { Object.defineProperty(map, 'get', {value() {return 19}, configurable:true}); return key; }
  console.log(map.get(argument()), map.get(key));
}
for (const set of [s, ws]) console.log(set.add(key) === set, set.has(key), set.delete(key));
for (const [f,other] of [[Map.prototype.get,w],[WeakMap.prototype.has,m],[Set.prototype.add,ws],[WeakSet.prototype.delete,s]]) {
  try { Reflect.apply(f,other,[key]); } catch(e) { console.log(e.name); }
}
const apply = Reflect.apply, write = WeakMap.prototype.set, read = WeakMap.prototype.get;
console.log(apply(write,w,[key,21]) === w, read.call(w,key));
const bound = write.bind(w); console.log(bound(key,23) === w, read.apply(w,[key]));
function invoke(apply, target, obj, x, y) { return apply(target,obj,[x,y]); }
function replace(f,t,list) { return [Array.isArray(list), list.join('-'), this === undefined].join('/'); }
console.log(invoke(replace,null,{},1,2), invoke(apply,write,w,key,25) === w, read.call(w,key));
let log=[];
function target(...xs){return xs.join(':')}
const rec={ get apply(){ log.push('get');return Function.prototype.apply; } };
target.apply=rec.apply;
console.log(target.apply(null,[(log.push('one'),1),(log.push('two'),2)]),log.join(','));
target.apply=function(t,list){return list.length+list[0]};console.log(target.apply(null,[4,5]));
target.call=function(t,a,b){return a-b};console.log(target.call(null,9,4));
function C(x){this.x=x} const B=C.bind({}); console.log(new B(12).x);
const symbol=Symbol('same'), other=Symbol('same'), proto={ get [symbol](){return this.n} };
const object=Object.assign(Object.create(proto),{n:5,[other]:6});
console.log(object[symbol],object[other],new Proxy(object,{get(){return 8}})[symbol]);
Object.defineProperty(object,symbol,{get(){return this.n+10}});console.log(object[symbol]);
function factory(){return class {#x=1;get(){return this.#x}static has(o){return #x in o}}}
const A=factory(), D=factory(), a=new A;
console.log(A.has(a),D.has(a),a.get(),A.has(new Proxy(a,{})));

// Warm the same site, then replace its holder, shadow it, and delete the shadow.
function lookup(map) { return map.get(key); }
const inherited = new Map([[key, 31]]);
for (let i=0;i<8;i++) lookup(inherited);
const holder = Object.create(Map.prototype);
Object.defineProperty(holder, 'get', {get(){return function(k){return this===inherited && k===key ? 37 : 0}}});
Object.setPrototypeOf(inherited, holder);
console.log(lookup(inherited));
inherited.other = 0;
Object.defineProperty(inherited, 'get', {value(){return 41}, configurable:true});
console.log(lookup(inherited)); delete inherited.get; console.log(lookup(inherited));

// Numeric hashing agrees with SameValueZero even at the int32 boundaries.
// Updating through -0 preserves the originally observable key order.
const numbers = new Map();
for (const n of [1,2,3,4,5,6,7,8,-0,NaN,Infinity,-Infinity,2**31,-(2**31),0.5]) numbers.set(n,n);
numbers.set(-0, 43);
console.log(numbers.size, numbers.get(0), Object.is([...numbers.keys()][8],0), numbers.has(Number('x')),
    numbers.has(-(2**31)-1),numbers.get(2**31));
class Half { #one=1; before=this.hasTwo(); #two=2; hasTwo(){return #two in this} }
const half = new Half();
console.log(half.before,half.hasTwo());
for (const method of [Map.prototype.get, Set.prototype.has, WeakMap.prototype.set, WeakSet.prototype.add,
    Reflect.apply, Function.prototype.call, Function.prototype.apply, bound]) {
    console.log(Function.prototype.toString.call(method).includes('[native code]'));
}
let calls = 0;
function receive(...args) { calls++; return args.join(':'); }
try { apply(receive, null, [1, (() => { throw 42 })()]); } catch (e) { console.log(e, calls); }
console.log(apply(receive, null, [1, ...[2]]), apply(receive, null, [,3]), calls);

// Explicit-this adapters must preserve the target's strictness, lexical this,
// argument count, and the exception that leaves the target.
function strictThis(a,b) { 'use strict'; return [this === undefined,a,b,arguments.length].join('/'); }
function sloppyThis(a,b) { return this === globalThis && arguments.length === 2; }
const lex = (function(){ return (x,y) => this.n + x + y; }).call({n:2});
console.log(Reflect.apply(strictThis,undefined,[3,4]),strictThis.call(undefined,3,4));
console.log(sloppyThis.apply(undefined,[3,4]),Reflect.apply(lex,{n:11},[3,4]));
let exceptions = 0;
function reject(x){ throw x; }
for (let i=0;i<1500;i++) {
    try { reject.apply(null,[key]); } catch (e) { if (e===key) exceptions++; }
}
console.log(exceptions,Reflect.apply(strictThis,undefined,[5,6]));
class Elements {
    #method() { return 7; }
    get #access() { return 14; }
    #value = 21;
    check() { return [#method in this,#access in this,this.#method(),this.#access,this.#value].join('/'); }
}
class Mixed {
    static #first = 1;
    #next = 2;
    static pair(o) { return [#first in o,#next in o].join('/'); }
}
console.log(new Elements().check(),Mixed.pair(Mixed),Mixed.pair(new Mixed));
const inheritedSymbol = Symbol('inherited');
const symbolHolder = new Proxy({}, {
    get(t,k,receiver) { return k===inheritedSymbol ? receiver.own : 0; },
    getPrototypeOf() { throw 'unexpected prototype walk'; }
});
const symbolReceiver = Object.create(symbolHolder);
Object.defineProperty(symbolReceiver,'own',{value:52});
console.log(symbolReceiver[inheritedSymbol]);

const decoratedKey = {[Symbol('own')]:1}, maps = [];
for (let i=0;i<32;i++) { const map=new WeakMap; map.set(decoratedKey,i); maps.push(map); }
for (let i=0;i<maps.length;i+=2) maps[i].delete(decoratedKey);
console.log(maps.every((map,i)=>i%2 ? map.has(decoratedKey) && map.get(decoratedKey)===i : !map.has(decoratedKey)));

const boundGet = WeakMap.prototype.get.bind(w);
const boundWrite = WeakMap.prototype.set.bind(w);
console.log(boundGet(), boundGet(key, 'extra') === read.call(w,key));
console.log(boundWrite(key) === w, boundGet(key));
console.log(boundWrite(key, 72, 'extra') === w, boundGet(key), boundWrite.length);
const prefixWrite = WeakMap.prototype.set.bind(w,key);
console.log(prefixWrite(73) === w, boundGet(key));
try { new boundWrite(key, 1); } catch (e) { console.log(e.name); }
