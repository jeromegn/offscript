function check(value, label) {
    if (!value) throw new Error(label);
}
function data(v) { return {value:v}; }
function configurable(v) { return {value:v, configurable:true}; }
function install(bag) { return Object.defineProperties({}, bag); }
const first=data(1), second=configurable(2);
const bag={a:first, b:second};
for (let i=0;i<20;++i) {
    const o=install(bag);
    check(o.a===1 && Object.getOwnPropertyDescriptor(o,'b').configurable,'warm bulk');
}
second.configurable=0;
first.value=7;
let o=install(bag);
check(o.a===7 && !Object.getOwnPropertyDescriptor(o,'b').configurable,'mutable fields');
bag.a=configurable(9);
bag.b={value:4,writable:true,enumerable:true};
o=install(bag);
check(Object.getOwnPropertyDescriptor(o,'a').configurable && Object.keys(o).join()==='b','changed prefix');
const target={};
bag.b={get:1};
try { Object.defineProperties(target,bag); throw Error('expected invalid getter'); }
catch (e) { check(e instanceof TypeError && !Reflect.ownKeys(target).length,'staged validation'); }
const shared={};
function rewrite(obj,key,desc) { return Object.defineProperty(obj,key,desc); }
for (const name of ['key', Symbol('sym'), 'x'.repeat(70)]) {
    rewrite(shared,name,{value:1,writable:true,configurable:true});
    rewrite(shared,name,{writable:true,configurable:true});
    check(shared[name]===1,'absent value');
    rewrite(shared,name,{value:2,writable:true,configurable:true});
    check(shared[name]===2,'replace writable value');
    rewrite(shared,name,{writable:false});
    check(!Object.getOwnPropertyDescriptor(shared,name).writable && shared[name]===2,'flags only');
}
function get(rows,i) { return rows[i]; }
const top=[{},undefined,,3];
let changing=top;
function read(i) { return changing[i]; }
function make(a) { const scoped=a; return i=>scoped[i]; }
const captured=make(top), other=make([11]);
const descs=[data(3),data(4)];
check(descs[0]!==descs[1] && descs[0].value===3,'independent descriptor literals');
for(let i=0;i<40;++i) check(read(0)===top[0] && captured(0)===top[0] && other(0)===11,'binding locations');
changing=[12]; check(read(0)===12,'read updated slot');
const inherited=Object.create(Array.prototype);
let calls=0;
Object.defineProperty(inherited,'2',{get(){calls++;return 22}});
Object.setPrototypeOf(top,inherited);
check(get(top,2)===22 && captured(2)===22 && calls===2,'hole on changed prototype');
check(get(top,1)===undefined && get(top,-0)===top[0] && get(top,1.5)===undefined,'numeric key');
check(get(top,{toString(){calls++;return '0'}})===top[0] && calls===3,'key coercion');
const proxy=new Proxy(top,{get(t,k){calls++;return Reflect.get(t,k)}});
check(get(proxy,0)===top[0] && calls===4,'proxy');
function early() {return later}
try { early(); throw Error('uninitialized'); } catch(e){check(e instanceof ReferenceError,'TDZ')}
const later=42;
check(early()===42,'initialized');

// An arrow specialized at a call site must still observe accessor and callee
// changes. A slow prototype read must run after the method lookup.
const savedCreate=Object.create, protoOne={}, protoTwo={};
let leafProto=protoOne;
const createLeaf=()=>Object.create(leafProto);
function invoke(f,i){return f(i)}
for(let i=0;i<40;i++) check(Object.getPrototypeOf(invoke(createLeaf))===protoOne,'warm create');
Object.defineProperty(Object,'create',{configurable:true,get(){leafProto=protoTwo;return function(p){return p}}});
check(invoke(createLeaf)===protoTwo,'replacement and argument order');
Object.defineProperty(Object,'create',{configurable:true,writable:true,value:savedCreate});
leafProto=3;
try{invoke(createLeaf);throw Error('invalid prototype')}catch(e){check(e instanceof TypeError,'invalid prototype')}
function fields(v){return {left:{value:v},right:{value:v,configurable:true}}}
let v1=fields(1), v2=fields(2);
check(v1!==v2 && v1.left!==v2.left && v1.right!==v1.left,'fresh descriptor map');
v1.left.value=31; check(v2.left.value===2,'independent descriptor fields');
let lateSink;
function storeSink(v) {lateSink=v}
for(let i=0;i<20;i++)storeSink(i);
check(lateSink===19,'global let');
console.log('ok');
