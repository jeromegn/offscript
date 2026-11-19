const descriptor = Object.getOwnPropertyDescriptor;
const has = Object.prototype.hasOwnProperty;
const hasOwn = Object.hasOwn;
const install = Object.defineProperty;
const assert = (b, m) => { if (!b) throw Error(m); };
function inspect(o, k) {
    return [Object.hasOwn(o,k),has.call(o,k),o.propertyIsEnumerable(k),k in o];
}
function valueOf(o,k) {
    const d=descriptor(o,k);
    return d===undefined?undefined:d.value;
}
function getterOf(o,k) {
    const d=descriptor(o,k);
    return d===undefined?undefined:d.get;
}
const expected = 42;
function guard(o,k) {
    const d=descriptor(o,k);
    return d!==undefined && hasOwn(d,'value') && d.value===expected;
}
function custom(o,k,read,owns) {
    const d=read(o,k);
    return d!==undefined && owns(d,'value') && d.value===expected;
}
function exercise(o) {
    for (let i=0;i<20;++i) {
        assert(!guard(o,'q') && !inspect(o,'q')[0], 'absent');
        o.q=42;
        assert(guard(o,'q') && inspect(o,'q').join()==='true,true,true,true','added');
        let calls=0;
        const get=()=>{++calls;return 1};
        install(o,'q',{get,enumerable:false});
        assert(!guard(o,'q') && getterOf(o,'q')===get && !calls,'accessor');
        assert(inspect(o,'q').join()==='true,true,false,true','redefined');
        delete o.q;
    }
}
exercise({});
const dictionary={};dictionary['x'.repeat(65)]=0;exercise(dictionary);
const array=[1,,undefined];
assert(hasOwn(array,'0') && !has.call(array,'1') && hasOwn(array,2),'indices');
assert(!descriptor(Object.freeze(array),'0').writable && hasOwn(array,'length'),'frozen');
assert(descriptor(new Uint8Array([9]),'0').value===9 && !hasOwn(new Uint8Array(1),'-0'),'typed');
assert(has.call('hi',1) && !Object.prototype.propertyIsEnumerable.call('hi','length'),'strings');
function mapped(x) { x=19; return valueOf(arguments,'0'); }
assert(mapped(0)===19 && valueOf(mapped,'name')==='mapped','lazy and mapped');
const sym=Symbol('key'), item={[sym]:expected};
assert(guard(item,sym) && !guard(item,Symbol('key')),'symbols');
const log=[];
const key={[Symbol.toPrimitive](){log.push('key');return 'x'}};
const proxy=new Proxy({x:42},{has(t,k){log.push('has');return false},getOwnPropertyDescriptor(t,k){log.push('own');return descriptor(t,k)}});
assert(guard(proxy,key) && hasOwn(proxy,key) && !(key in proxy),'proxy');
assert(log.join()==='key,own,key,own,key,has','trap order');
const hiding=new Proxy(Object.freeze({x:1}),{getOwnPropertyDescriptor(){return undefined}});
try {hasOwn(hiding,'x');throw Error('invariant')} catch(e){assert(e instanceof TypeError,'invariant')}
log.length=0;
try {hasOwn(null,key)} catch(e){assert(e instanceof TypeError && !log.length,'static order')}
try {has.call(null,key)} catch(e){assert(e instanceof TypeError && log.join()==='key','method order')}
const a=descriptor(item,sym), b=descriptor(item,sym);
a.value=3; const target={};install(target,'v',a);
assert(a!==b && b.value===42 && target.v===3,'fresh');
assert(custom(item,sym,descriptor,(d,k)=>{d[k]=0;return true})===false,'mutated descriptor');
assert(custom(item,sym,descriptor,()=>0)===0,'falsy result');
let reads=0;
assert(custom({},'k',()=>({get value(){++reads;return expected}}),hasOwn) && reads===1,'replaced callee');
const oldCall=Function.prototype.call;
let hooked;
try {
    Function.prototype.call=function(t,k){return this===has && k==='missing'};
    hooked=has.call(item,'missing');
} finally { Function.prototype.call=oldCall; }
assert(hooked,'changed call');
const old=Object.prototype.hasOwnProperty;
try {
    Object.prototype.hasOwnProperty=()=>123;
    assert(item.hasOwnProperty('no')===123 && !hasOwn(item,'no'),'changed method');
} finally { Object.prototype.hasOwnProperty=old; }
const inherited=()=>13;
install(Object.prototype,'get',{__proto__:null,configurable:true,get:inherited});
try { assert(getterOf(item,sym)===13,'inherited descriptor field'); }
finally { delete Object.prototype.get; }
function direct(o,k) { const d=descriptor(o,k);return d.value; }
try {direct({},'q');throw Error('missing')} catch(e){assert(e instanceof TypeError,'missing');}
let escaped;
assert(custom({q:42},'q',descriptor,d=>{escaped=d;return false})===false,'escaped');
assert(escaped.value===42 && escaped.enumerable && escaped.configurable && escaped.writable,'snapshot');
function shadow(o,k,undefined){const d=descriptor(o,k);return d===undefined?undefined:d.value;}
assert(shadow({x:0},'x',0)===0,'shadow');
const idxProxy=new Proxy(function(){},{getOwnPropertyDescriptor(){throw Error('function trap')}});
try {Object.hasOwn(idxProxy,'name');throw Error('missed trap')} catch(e){assert(e.message==='function trap','callable proxy')}
const inheritedIndex=Object.create(new Proxy({}, {has(t,k){return k==='12'}}));
assert('12' in inheritedIndex && !('0' in Object.create(null)),'membership crossing');
function guardedGetter(read, env) {
    with (env) {
        return function(o,k) {
            const d=read(o,k);
            return d===undefined?undefined:d.get;
        };
    }
}
const observe=guardedGetter(descriptor,{get undefined(){
    install(Object.prototype,'get',{__proto__:null,configurable:true,get(){return this.value}});
}});
try {assert(observe({q:19},'q')===19,'inherited field changed after snapshot');}
finally {delete Object.prototype.get;}
// One site alternates representations. A dictionary can shadow the inherited
// method, delete the shadow, and change the prototype supplying the method.
function ownAt(o, key) { return o.hasOwnProperty(key); }
const small = { field: 1 }, many = { field: 2 };
many['local'.repeat(16)] = 3;
const pair = [small, many], fieldName = ['fi', 'eld'].join('');
for (let i = 0; i < 32; ++i) assert(ownAt(pair[i % 2], fieldName), 'alternating hit');
delete many.field;
assert(!ownAt(many, fieldName) && ownAt(small, fieldName), 'deleted dictionary slot');
install(many, 'hasOwnProperty', {configurable:true, get(){ return () => 73; }});
assert(ownAt(many, fieldName)===73, 'dictionary getter shadows method');
delete many.hasOwnProperty;
Object.setPrototypeOf(many, {hasOwnProperty(){return this===many ? 11 : 12}});
assert(ownAt(many, fieldName)===11 && ownAt(small, fieldName), 'live prototype method');

console.log('own queries ok');
