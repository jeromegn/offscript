// Check comparison semantics at polymorphic sites and in branches.
function compare(a,b) { return [a===b, a!==b, a===b?1:2, !!a, a==null, a===undefined]; }
let t="xgreen".slice(1), object={}, symbol=Symbol("x"), f=()=>{};
let rope=t+"!".repeat(140);
for(const [a,b] of [[NaN,NaN],[-0,0],[1,Math.sqrt(1)],[t,t],[t,"green"],[rope,("x"+rope).slice(1)],[1n,BigInt("1")],[0n,0],[symbol,symbol],[symbol,Symbol("x")],[object,object],[{},{}],[f,f],[undefined,null],[false,0],[new Number(2),2]]) {
    console.log(compare(a,b).join(","));
}
function tags(x) {return [typeof x==="string",typeof x==="function",typeof x==="number",
    typeof x==="object",typeof x==="undefined",typeof x==="symbol",typeof x==="bigint"].join(",");}
for(const x of [t,f,3.5,object,null,undefined,symbol,2n,new Proxy(f,{})]) console.log(tags(x));
console.log(typeof absentEqualityOperand === "undefined");
function shadows(undefined,x) { return [x === undefined, x == undefined, typeof undefined].join(","); }
console.log(shadows("7",7),shadows("7","7"));
class C {} class D extends C {}
const B=C.bind(null), custom={ [Symbol.hasInstance](x){return x===symbol;} };
console.log(new D() instanceof B, symbol instanceof custom, {} instanceof custom);
let calls=0;
const coercible={valueOf(){calls++;return 3;}};
console.log(coercible==null, coercible===3, calls, coercible==3, calls);
const pr = Proxy.revocable([],{}), pc = Proxy.revocable(()=>{}, {});
console.log(Array.isArray(new Proxy(pr.proxy,{})), typeof pc.proxy === "function");
pr.revoke(); pc.revoke();
try { Array.isArray(pr.proxy); } catch (e) { console.log(e.name); }
console.log(typeof pc.proxy === "function");
let visits=0;
const steps={get value(){return ++visits < 3;}};
while (!!steps.value) {}
if (!steps.value) ++visits;
console.log(visits);
function present(value) {
    return () => [typeof value === 'undefined', value === undefined, !!value].join(',');
}
console.log(present()(), present('hello')());
let instanceReads = 0;
function Hook() {}
Object.defineProperty(Hook, Symbol.hasInstance, {get() {
    ++instanceReads;
    return function(x) { return x === symbol; };
}});
console.log(symbol instanceof Hook, {} instanceof Hook, instanceReads);
const literalOwner = {green:1};
for (const label in literalOwner) {
    console.log(label === 'green', label !== 'Green', label === 'greenish');
}

function ordered(a, b) { return [a < b, a <= b, a > b, a >= b].join(","); }
for (const pair of [[-536870912, 536870911], [0, -0], [536870912, 536870911],
                    [NaN, NaN], ["10", "2"], [1n, 1.5]]) {
    console.log(ordered(...pair));
}
let order = "";
const left = {valueOf() { order += "L"; return 4; }};
const right = {valueOf() { order += "R"; return 5; }};
console.log(ordered(left, right), order);

// Compare runtime strings to literals in both operand orders. A slice can
// start inside its backing array. Flattening a rope must preserve that span.
function literalPair(a, b) { return [a === b, b === a, a !== b].join(","); }
const fromHost = s => JSON.parse(s);
const narrow = fromHost('"\\u00e9"'), wide = fromHost('"\\u03bb"');
console.log(literalPair(("x" + narrow).slice(1), "é"));
console.log(literalPair(("x" + wide).slice(1), "λ"));
const longLeft = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ--";
const composed = longLeft + wide + longLeft;
console.log(literalPair(composed, "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ--λ0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ--"));
console.log(literalPair(composed, "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ--δ0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ--"));
