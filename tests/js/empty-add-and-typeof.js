const v = {[Symbol.toPrimitive](hint) { console.log(hint); return 17; }};
console.log(v+"", ""+v, ""+(-0), 12n+"", null+"");
for (const value of [Symbol("x"), {[Symbol.toPrimitive](){return {};}}]) {
    try { console.log(""+value); } catch (e) { console.log(e.name); }
}
console.log(typeof noSuchBinding === "undefined", "function" != typeof (()=>1));
try { console.log(typeof delayed === "undefined"); let delayed; } catch(e) { console.log(e.name); }
console.log(typeof v === "unknown", typeof v !== "unknown");
let count=0;
console.log(typeof ({get f(){++count;return () => 2;}}).f === "function",count);
function hasHook(obj) {return typeof obj.hook === "function";}
const prototype = {}, receiver=Object.create(prototype);
for(let i=0;i<4;i++)console.log(hasHook(receiver));
prototype.hook=()=>1;
console.log(hasHook(receiver));
receiver.hook=1;
console.log(hasHook(receiver));
delete receiver.hook;
let got=0;
Object.defineProperty(prototype,"hook",{get(){got++;return 0;},configurable:true});
console.log(hasHook(receiver),got);
Object.setPrototypeOf(receiver,new Proxy({},{get(){got++;return () => 1;}}));
console.log(hasHook(receiver),got);
try { hasHook(null); } catch(e){console.log(e.name);}

function advance(instance, next) {
    const record = instance, before = record.props;
    record.props = next;
    if (before !== next && typeof record.didUpdate === "function") record.didUpdate(before);
    return record.props;
}
class Component {
    didUpdate(old) { this.log.push(old + this.props); }
}
const component = new Component();
component.props = 1;
component.log = [];
console.log(advance(component, 2), advance(component, 2), component.log.join(","));
function assignmentOrder() {
    let visited = false;
    try { later.field = (visited = true); } catch (error) { console.log(error.name, visited); }
    try { later.field = other; } catch (error) { console.log(error.name); }
    const later = {}, other = 7;
    let current = later;
    current.field = (current = {}, other);
    console.log(later.field, current.field);
}
assignmentOrder();

function locals(n) {
    if (n < 0) return typeof value;
    let value = n;
    const fixed = value + 1;
    try { fixed = n; } catch (e) { value += e.name === "TypeError"; }
    { const value=10; if (value!==10) throw 1; }
    return value + fixed;
}
try { locals(-1); } catch(e) { console.log(e.name); }
console.log(locals(2));
function closure(n) { const local=n; return ()=>local; }
console.log(closure(3)());
function savedReceiver(obj, other) {
    return obj.method(obj = other);
}
const original = {name:"original", method(arg){return this.name+":"+arg.name;}};
console.log(savedReceiver(original,{name:"replacement"}));
function capturedReceiver() {
    let obj = {name:"initial",get method() {
        obj={name:"replacement"};
        return function(){return this.name;};
    }};
    return obj.method();
}
console.log(capturedReceiver());
