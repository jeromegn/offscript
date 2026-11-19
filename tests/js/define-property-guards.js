const define = Object.defineProperty;
const proto = {};
function make(v) {
    const o = Object.create(proto);
    Object.defineProperty(o, 'fixed', {value:v});
    Object.defineProperty(o, 'meta', {value:2, configurable:true});
    return o;
}
function put(o,k,d) { return Object.defineProperty(o,k,d); }
function fixed(o,k,v) { return Object.defineProperty(o,k,{value:v}); }
function assert(ok, label) { if (!ok) throw new Error(label); }
function throws(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
for (let i=0;i<32;i++) {
    const o=make(i), d=Object.getOwnPropertyDescriptor(o,'fixed');
    assert(Object.getPrototypeOf(o)===proto && Reflect.ownKeys(o).join(',')==='fixed,meta','layout');
    assert(d.value===i && !d.configurable && !d.enumerable && !d.writable,'flags');
}
let log=[];
const getter={get enumerable(){log.push('e');return true},get value(){log.push('v');return 13}};
assert(put({},'a',getter).a===13 && log.join('')==='ev','descriptor getters');
const observed=new Proxy({value:1},{has(t,k){log.push('h'+k);return k in t},get(t,k){log.push('g'+k);return t[k]}});
log=[]; put({},'z',observed);
assert(log.join() === 'henumerable,hconfigurable,hvalue,gvalue,hwritable,hget,hset','descriptor proxy');
define(Object.prototype,'writable',{get(){log.push('inherited');return true},configurable:true});
try {
    const o=make(7); o.fixed=8;
    assert(o.fixed===8 && log.includes('inherited'),'prototype invalidation');
} finally {delete Object.prototype.writable;}
const replacement=function(o,k,d){assert(this===Object,'receiver');return d};
Object.defineProperty=replacement;
try {
    let seen=[];
    Object.defineProperty=function(o,k,d){seen.push([this,k,d]);return o};
    make(9);
    assert(seen.length===2 && seen[0][0]===Object && seen[0][1]==='fixed' && seen[0][2].value===9,'named replacement');
    assert(seen[1][1]==='meta' && Reflect.ownKeys(seen[1][2]).join()==='value,configurable','named flags');
    Object.defineProperty=replacement;
    const d=fixed({},'a',5);
    assert(Reflect.ownKeys(d).join()==='value' && d.value===5 && Object.getPrototypeOf(d)===Object.prototype,'materialized argument');
} finally {Object.defineProperty=define;}
let order=[];
define(Object,'defineProperty',{configurable:true,get(){order.push('callee');return define}});
try {
    const r=Object.defineProperty((order.push('target'),{}),(order.push('key'),'x'),{value:11});
    assert(order.join()==='callee,target,key' && r.x===11,'method accessor');
} finally {define(Object,'defineProperty',{value:define,configurable:true,writable:true});}
const create=Object.create;
Object.create=function(p){assert(this===Object,'create this');return {p}};
try {assert(Object.create(proto).p===proto,'create replacement')} finally {Object.create=create;}
let target={};
const proxy=new Proxy(target,{defineProperty(t,k,d){log.push(k);return Reflect.defineProperty(t,k,d)}});
assert(fixed(proxy,'p',6)===proxy && target.p===6 && log.pop()==='p','proxy receiver');
assert(throws(()=>fixed(Object.preventExtensions({}),'x',1)), 'nonextensible');
const frozen=Object.freeze({a:NaN});
fixed(frozen,'a',NaN); assert(throws(()=>fixed(frozen,'a',0)),'frozen');
const bag={}; const sym=Symbol();
define(bag,'z',{enumerable:true,get(){log.push('z');return {value:1}}});
define(bag,'2',{enumerable:true,get(){log.push('2');return {value:2}}});
define(bag,'1',{enumerable:true,get(){log.push('1');return {value:3}}});
log=[]; Object.defineProperties({},bag); assert(log.join()==='1,2,z','conversion order');
bag[sym]={get:1}; const empty={};
assert(throws(()=>Object.defineProperties(empty,bag)) && Reflect.ownKeys(empty).length===0,'staging');
const ancestor=Object.create(null), custom=Object.create(ancestor);
custom.value=42;
put({},'warm',custom);
Object.setPrototypeOf(ancestor,{get enumerable(){log.push('changed parent');return true}});
const inherited=put({},'changed',custom);
assert(Object.keys(inherited).join()==='changed' && log.pop()==='changed parent','watched parent changed');
let keyOrder=[];
const observedKey={toString(){keyOrder.push('key');return 'x'}};
put({},observedKey,{get value(){keyOrder.push('value');return 1}});
assert(keyOrder.join()==='key,value','key conversion before descriptor');
assert(throws(()=>Object.defineProperty({},'incomplete')),'missing descriptor');
const view=new Uint8Array(3), a=[1,2];
put(a,'length',{value:1}); assert(a.length===1,'array length');
put(view,'1',{value:23}); assert(view[1]===23,'typed index');
assert(put({},sym,{value:19})[sym]===19,'symbol');
const aliased={}; Object.defineProperties(aliased,{a:{value:1},b:aliased});
assert(aliased.a===1 && aliased.b===undefined,'aliased descriptor');
const globalKey='__define_guard_own';
try {put(globalThis,globalKey,{value:1,configurable:true});assert(globalThis[globalKey]===1,'global')} finally {delete globalThis[globalKey];}
console.log('ok');
