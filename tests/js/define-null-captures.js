const create = Object.create, put = Object.defineProperty, many = Object.defineProperties;
const describe = Object.getOwnPropertyDescriptor, proto = Object.getPrototypeOf;
const api = {__proto__:null, alloc:create, install:put, batch:many};
function check(v) { if (!v) throw Error("failed assertion"); }
function own(o,k){ return Object.prototype.hasOwnProperty.call(o,k) }
function fixed(o,k,v){ return put(o,k,{__proto__:null,value:v}); }
function recipe(o,k,v){return api.install(o,k,{enumerable:false,value:v,"__proto__":null,writable:true,configurable:false})}
function overwrite(fn,t,k,v){return fn(t,k,{configurable:false,__proto__:null,value:v,writable:true})}
function factory(v){return {value:v, __proto__:null, configurable:true}}
const descPool=factory(4);
for(let i=0;i<40;i++){
    const o=api.alloc(null);
    check(fixed(o,'a',i)===o && o.a===i && !describe(o,'a').configurable);
    recipe(o,'b',i);
    const b=describe(o,'b');
    check(b.writable && !b.enumerable && !b.configurable);
    overwrite(api.install,o,'b',i+1);
    check(o.b===i+1);
}
let calls=0;
function poison(){++calls;throw Error("poison")}
const names=['enumerable','writable','configurable','get','set','value'];
for(const field of names)put(Object.prototype,field,{__proto__:null, configurable:true,get:poison});
const getProto=Object.getPrototypeOf;
let last,seen=0;
try {
    Object.create=poison;
    Object.defineProperty=function(t,k,d){last=d;++seen;return this};
    const o=create(null);
    fixed(o,'plain',1);
    recipe(o,'mixed',2);
    descPool.value=5;
    put(o,'pool',descPool);
    api.install(o,'made',factory(6));
    const bag={__proto__:null, one:descPool,two:factory(7)};
    const b=create(null,bag), c=api.batch(create(null),bag);
    check(b.one===5 && b.two===7 && c.two===7 && o.plain===1 && o.made===6 && o.mixed===2 && o.pool===5);
    check(Object.defineProperty(o,'x',{writable:false,__proto__:null,value:99})===Object);
    check(getProto(last)===null && Reflect.ownKeys(last).join()==='writable,value' && last.writable===false && !own(last,'configurable'));
    let r=overwrite(function(t,k,d){last=d;return 42},o,'b',3);
    check(r===42 && getProto(last)===null && Reflect.ownKeys(last).join()==='configurable,value,writable');
    const sym=Symbol();
    const proxy=new Proxy({}, {defineProperty(t,k,d){check(k===sym && d.value===12 && !own(d,'writable'));return true}});
    fixed(proxy,sym,12);
    try {fixed(Object.freeze({}),'x',1);throw Error()} catch(e){check(e instanceof TypeError)}
    check(seen===1 && calls===0);
} finally {
    for(const k of names) delete Object.prototype[k];
    Object.defineProperty=put;
    Object.create=create;
}
function echo(a,b,d){return d}
let v=3, __proto__=8;
for(const d of [echo(0,0,{['__proto__']:null,value:v}),echo(0,0,{__proto__,value:v}),echo(0,0,{__proto__(){},value:v})])
    check(proto(d)===Object.prototype && own(d,'__proto__'));
const h={ get func(){h.changed=true;return function(t,k,d){check(this===h);return d}} };
last=h.func(0,0,{__proto__:null,value:h.changed});
check(last.value===true && proto(last)===null);
// A warmed holder slot can change value without changing shape. Turning
// the slot into an accessor changes the shape and must invoke the getter.
const samplePrototype = {};
const holder = {__proto__:null, make:create};
const makeFromHolder = () => holder.make(samplePrototype);
for (let i=0; i<50; ++i) check(proto(makeFromHolder())===samplePrototype);
holder.make = function(p){check(this===holder); return p};
check(makeFromHolder()===samplePrototype);
let reads=0;
put(holder,'make',{get(){++reads;return create}});
check(proto(makeFromHolder())===samplePrototype && reads===1);

// The in-place data update must distinguish an omitted flag from false.
const existing = {};
put(existing,'k',{value:1,writable:true,enumerable:true,configurable:true});
fixed(existing,'k',2);
let attrs=describe(existing,'k');
check(attrs.value===2 && attrs.enumerable && attrs.writable && attrs.configurable);
recipe(existing,'k',3);
attrs=describe(existing,'k');
check(attrs.value===3 && !attrs.enumerable && attrs.writable && !attrs.configurable);
console.log("ok");
