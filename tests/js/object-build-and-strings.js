function build(source, dest) {
    for (const k in source) dest[k] = source[k];
    return dest;
}
const input = {a:1,b:2,c:3}, proto = Object.create(null);
const fresh = () => Object.create(proto);
for (let n=0; n<4; n++) build(input, fresh());
let assigned = 0;
Object.defineProperty(proto, "b", {set(v){assigned+=v}, configurable:true});
let o = build(input, fresh());
console.log(Object.keys(o).join(","), assigned);
delete proto.b;
o = build({"3":"a","1":"b",b:1,a:2}, fresh());
console.log(Object.keys(o).join(","), o[3], Object.getOwnPropertyDescriptor(o,"b").writable);
console.log(Object.keys(build({c:1}, fresh())).join(","));
function literal(x) {
    return {a:x,b:(x+=1),c:x,d:(x+=1),e:x,f:x+1};
}
console.log(JSON.stringify(literal(1)));
const special = {__proto__:null, a:0, b:1, c:2, b:3, fn:function(){}};
console.log(Object.getPrototypeOf(special), Object.keys(special).join(","),special.b,special.fn.name);
let log="";
const t={get v(){log+="v";throw 7}};
try { ({a:1,b:2,c:t.v,d:(log+="d")}); } catch(e){console.log(e,log);}
let digits = true;
for (let i=0; i<=256; ++i) {
    const expected = (i<10?"":i<100?String.fromCharCode(48+Math.floor(i/10)):String.fromCharCode(48+Math.floor(i/100),48+Math.floor(i/10)%10))+String.fromCharCode(48+i%10);
    for (const actual of [String(i),''+i,i+'',`${i}`,i.toString()]) if(actual!==expected)digits=false;
}
console.log(digits);
console.log([-0,-1,1.25,1e25,NaN,Infinity,-Infinity].map(x=>''+x).join(","));
const wide="a\ud800\u03bb", rope=wide.repeat(90)+wide;
console.log(rope===rope.slice(),rope.length,rope.charCodeAt(1),rope[2],rope.indexOf(wide,3),JSON.stringify(rope.substring(1,3)));

const stable = Object.create(null);
for (let i = 0; i < 4; i++) build(input, Object.create(stable));
Object.defineProperty(stable,"c",{value:99,writable:false,configurable:true});
const blocked=build(input,Object.create(stable));
console.log(Object.keys(blocked).join(","),blocked.c);
delete stable.c;
Object.setPrototypeOf(stable,{set a(v){assigned+=10*v;}});
const inherited=build(input,Object.create(stable));
console.log(Object.keys(inherited).join(","),assigned);
const spellings={"1":"one","01":"leading","255":"last","0255":"other","256":"next"};
for (const k in spellings) String(Number(k));
console.log(spellings[1],spellings["01"],spellings[255],spellings["0255"],spellings[256]);
function together(a,b){return a+b}
const tail="xgreen".slice(1), head="yworld".slice(1);
for(const suffix of ["!","λ","ÿ","",head]) {
    const first=together(tail,suffix), next=together(first,"?");
    console.log(first,next,tail);
}
function classify(x) {
    switch (x) {
        case "": return 0;
        case "\ud800": return 1;
        case "green": return 2;
        default: return 3;
    }
}
const word = "xgreen".slice(1);
console.log(["", String.fromCharCode(0xd800), word, Object(word), Symbol("green"), undefined].map(classify).join(","));
function shadow(undefined) {
    const text = { valueOf() { return 42; }, toString() { return "named"; } };
    return [text === undefined, '' + text, `${text}`].join(",");
}
console.log(shadow({}));
function enumeratedAssignment(source) {
    let first = {}, dest = first, redirected = {};
    for (let k in source) {
        dest[k] = (dest = redirected, k = "other", 7);
    }
    return [JSON.stringify(first),JSON.stringify(redirected)].join("/");
}
console.log(enumeratedAssignment({original:1}));

function shadowedLiteral(x) {
    with ({x: "inner"}) { return {a:x,b:x,c:x,d:x,e:x,f:x}; }
}
console.log(Object.values(shadowedLiteral("outer")).join(","));

for (const n of [-0, 9, 10, 99, 100, 255, 999, 1000, -1, 1.5]) {
    const short = "ÿ" + n;
    console.log(short, n + "a", short + "!", "λ" + n);
}

for (const n of [9999, -9999, 12345678, -12345678]) {
    const leading = "ÿ" + n, trailing = n + "x";
    console.log(leading + "!", trailing + "é", leading, trailing);
}
console.log("é".padEnd(3,"λ"), "λ".padStart(4,"ÿ"), "x".padEnd(3,"abx"));
console.log(Array.from("\ud800A𠮷\udc00", c => c.charCodeAt(0) + "/" + c.length).join(","));

for (const prefix of ["ÿ", "λ"]) {
    const view = (prefix.repeat(48) + "ababa" + prefix).slice(12);
    console.log(view.indexOf("aba", 37), view.startsWith("abab", 36),
        view.includes("abac"), view.endsWith(prefix), view.indexOf(""));
}

for (const s of ["abcØ", "aÿ", "Aµ", "aß", "ÉA", "AΣ", "A\ud800"]) {
    const heapText = ("!" + s).slice(1);
    console.log(JSON.stringify([s.toUpperCase(), heapText.toLowerCase(), s]));
}

for (const suffix of ["a", "ÿb", "céd", "efgÿ", "abλ", "12345"]) {
    let kept = "begin".slice(1) + ".";
    const next = kept + suffix;
    console.log(kept, next, next + ".", kept + "!");
}

const seenUnits = [];
const units = [65, 0x1ff, 0xd800, -1].map(n => ({valueOf() { seenUnits.push(n); return n; }}));
console.log(JSON.stringify(String.fromCharCode(...units)), seenUnits.join(","));
console.log([2, 5, 16, 36].map(radix => (-9007199254740991).toString(radix)).join(","));
console.log(JSON.stringify(",,x,,".split(",")), "λβ".includes("β"));
