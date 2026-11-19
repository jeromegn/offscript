// Ordinary calls read the callee and receiver before evaluating arguments.
function id(x) { return x }
function other(x) { return x + 10 }
function snapshot(x) {
    let f = id;
    const first = f((f = other, x));
    const o = {m: id};
    const second = o.m((o.m = other, x));
    return [first, f(x), second, o.m(x)];
}
console.log('order', snapshot(4).join(','));

function registers(a,b,c,d,e,f) {
    function collect(a,b,c,d,e,f) { return [a,b,c,d,e,f].join(':') }
    function third(a,b,c) { return c }
    const short = third(a);
    const wide = collect(a,b,c,d,e,f);
    return [short===undefined,wide,[a,b,c,d,e,f].join('')];
}
console.log('windows', registers(1,2,3,4,5,6).join(','));
function invocation(f,a,b,c,d,e,fifth) {
    const first = f(a);
    const next = f(a,b,c);
    return [first,next,b,c,d,e,fifth];
}
function count() { return arguments.length }
console.log('count', invocation(count,1,2,3,4,5,6).join(','));
const shape={m:id},child=Object.create(shape);
function method(o,x) { return o.m(x) }
console.log('method',method(child,2));
shape.m=other;
console.log('replace',method(child,2));
Object.defineProperty(child,'m',{get(){ return id.bind(null,17) }});
console.log('accessor',method(child,3));
const hooked = new Proxy(id,{apply(target,receiver,args){ return args[0]+23 }});
console.log('proxy',invocation(hooked,2,3,4,5,6,7).slice(0,2).join(','));
let n=0;
function def(a=++n) { return a }
function rest(...xs) { return xs.join(';') }
console.log('forms',def(),def(13),rest(1,3,5,7,9,11));
function run(f,x){return f(x)}
try { run(class C{},2); } catch(e){ console.log('class',e.name) }
function* gen(x){yield x+1}
async function task(x){return x+2}
console.log('generator',run(gen,3).next().value);
run(task,3).then(x=>console.log('async',x));
let clean='';
function unwind(x) { try { if (x) return unwind(x-1); throw Error('end') } finally { clean+=x } }
try {run(unwind,3)}catch(e){console.log('finally',e.message,clean)}
function level(x){return 1+level(x+1)}
try{run(level,0)}catch(e){console.log('depth',e.name)}
function after(o,x){return o.m(x)}
for(let i=0;i<40;i++) after(shape,i);
console.log('after',after(shape,7));

// Reuse the same site beyond its first completed call before replacing it.
function first(x){return x}
function second(x){return x+1}
let selected=first;
function through(x){return selected(x)}
function closure(k){return function(x){return x+k}}
let sequence=[];
for(let i=0;i<36;i++){
    if(i===10)selected=second;
    if(i===20)selected=closure(7);
    if(i===25)selected=closure(13);
    if(i===30)selected=first;
    const x=through(i);
    if(i%5===0)sequence.push(x);
}
console.log('warm',sequence.join(','));
function lexicalThis(){
    const f=()=>this.value;
    let value;
    for(let j=0;j<8;j++)value=f(j);
    return value;
}
console.log('lexical',lexicalThis.call({value:32}));
function changedMethod(){
    const o={m:first},next=Object.create(o);
    let result='';
    for(let j=0;j<6;j++){
        if(j===4)o.m=function(){return this.tag};
        next.tag=j+10;
        result+=next.m(j)+' ';
    }
    return result.trim();
}
console.log('holder',changedMethod());

// Cross a page-sized feedback window with an arrow capturing a receiver.
function duringWindow(receiver) {
    const select = receiver === null ? first : (value => value);
    let result = 0;
    for (let i = 0; i < 10096; i++) result += select(i);
    return result;
}
console.log('threshold', duringWindow(null), duringWindow({}));
