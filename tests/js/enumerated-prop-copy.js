function copy(source) {
    const dest = {};
    for (const k in source) {
        if (Object.prototype.hasOwnProperty.call(source, k)) dest[k] = source[k];
    }
    return dest;
}
const proto = {inherited: 99, hidden: 7};
const input = Object.assign(Object.create(proto), {x:4, 12:12, 2:2, y:5});
Object.defineProperty(input, "hidden", {value:3});
input[Symbol("other")] = 1;
console.log(Object.keys(copy(input)).join(","));
const editable = {a:1, b:2, c:3};
let order = [];
for (const k in editable) {
    order.push(k);
    if (k === "a") { delete editable.b; editable.d=4; }
}
console.log(order.join(","));
let read=0, written=0;
const source = {get x() { read++; return 8; }};
const receiver = Object.create({set x(value){written=value;}});
for (const k in source) receiver[k]=source[k];
console.log(read, written, Object.keys(receiver).length);
let traps=[];
const proxy=new Proxy({z:4},{ownKeys(t){traps.push("keys");return Reflect.ownKeys(t);},
    getOwnPropertyDescriptor(t,k){traps.push("desc");return Reflect.getOwnPropertyDescriptor(t,k);}});
for (const k in proxy) console.log(k,proxy[k]);
console.log(traps.join(","));
const funcs=[];
for(const k in {alpha:1,beta:2})funcs.push(()=>k);
console.log(funcs[0](),funcs[1]());
const greek = {short:11, "😀":22, 9:33};
const swapped = {"😀":1, short:2, 9:3};
const data = Object.freeze({short:7});
for (const key in greek) {
    swapped[key] = greek[key];
    console.log(key, key.length, swapped[key], data[key]);
}
let watch = {a:1, b:2}, runs=[];
for (const key in watch) {
    runs.push(key);
    if(key==="a")Object.defineProperty(watch,"b",{enumerable:false});
}
console.log(["a","a,b"].includes(runs.join(",")), Object.keys(watch).join(","));
Object.defineProperty(Object.prototype,"enumTail",{value:5,enumerable:true,configurable:true});
try { let keys=[];for(const k in {a:1})keys.push(k);console.log(keys.join(",")); }
finally { delete Object.prototype.enumTail; }
// A compact transition seen on a previous copy does not bypass a prototype setter.
function put(target, source) {
    for (const key in source) target[key] = source[key];
    return target;
}
const numbers = {p:1,q:2};
for (let i=0;i<5;i++) put({},numbers);
let total=0;
const inheritedSetter = Object.create({set q(n){total+=n;}});
put(inheritedSetter,numbers);
console.log(total,Object.keys(inheritedSetter).join(","));
console.log(Object.keys(put(Object.preventExtensions({}),numbers)).length);
let conversions=0;
for(let key in numbers) {
    key = { [Symbol.toPrimitive]() { ++conversions; return "alternate"; } };
    const next={alternate:3}; next[key]=next[key]+1;
    console.log(next.alternate);
}
console.log(conversions);
const inheritedKeys=Object.create({keep:1});
inheritedKeys.first=1; inheritedKeys.remove=2;
const visited=[];
for(const k in inheritedKeys){
    visited.push(k);
    if(k==="first")delete inheritedKeys.remove;
}
console.log(visited.join(","));
// Reuse a warmed transition while Object.prototype itself changes.
let intercepted=0;
Object.defineProperty(Object.prototype,"q",{configurable:true,set(n){intercepted=n;}});
try {
    const fresh=put({},numbers);
    console.log(intercepted, Object.hasOwn(fresh,"q"), fresh.p);
} finally { delete Object.prototype.q; }
Object.defineProperty(Object.prototype,"q",{configurable:true,writable:false,value:9});
try {
    const fresh=put({},numbers);
    console.log(fresh.q,Object.hasOwn(fresh,"q"));
    try {
        (function strictCopy(obj) {
            "use strict";
            for (const k in numbers) obj[k]=numbers[k];
        })({});
    } catch(e) { console.log(e.name); }
} finally { delete Object.prototype.q; }
function element(config,defaults) {
    const props={};
    for(const name in config)
        if(Object.prototype.hasOwnProperty.call(config,name) && name!=="key") props[name]=config[name];
    for(const name in defaults)
        if(props[name]===undefined) props[name]=defaults[name];
    return {key:""+config.key, props};
}
const supplied=Object.create({inherited:1});
supplied.key=7; supplied.count=0; supplied.empty=undefined;
const result=element(supplied,{count:8,empty:9});
console.log(typeof result.key, result.key, Object.keys(result.props).join(","), result.props.count, result.props.empty);
