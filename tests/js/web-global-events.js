// Node has EventTarget but no worker-like global target. Compare the shared
// dispatch semantics on an ordinary target there; exercise the global here.
const isGlobal = typeof self !== 'undefined';
const target = isGlobal ? self : new EventTarget();
function check(x) { if (!x) throw new Error('global events'); }
let seen = [];
function first(e) { seen.push('first'); check(this === target && e.target === target); }
target.addEventListener('test', first);
target.addEventListener('test', first);
target.addEventListener('test', () => seen.push('once'), {once:true});
check(target.dispatchEvent(new Event('test')));
target.dispatchEvent(new Event('test'));
target.removeEventListener('test', first);
check(seen.join() === 'first,once,first');
if (isGlobal) {
    check(self === globalThis);
    const proto = Object.getPrototypeOf(globalThis);
    check(onerror === null && onunhandledrejection === null && onrejectionhandled === null);
    const f = function(e) { check(this === globalThis); return false; };
    onerror = f;
    check(onerror === f);
    check(!dispatchEvent(new Event('error', {cancelable:true})));
    let lookedUp=false;
    onerror={get handleEvent(){lookedUp=true;}};
    dispatchEvent(new Event('error'));
    check(!lookedUp);
    onerror = 42; check(onerror === null);
    onerror = () => true;
    check(dispatchEvent(new Event('error', {cancelable:true})));
    onerror = null;
    const order=[];
    onrejectionhandled = () => order.push(1);
    addEventListener('rejectionhandled', () => order.push(2));
    onrejectionhandled = () => order.push(3);
    dispatchEvent(new Event('rejectionhandled'));
    check(order.join() === '3,2');
    onrejectionhandled = null;
    check(Object.getPrototypeOf(globalThis) === proto);
    check(EventTarget.prototype.dispatchEvent.call(globalThis,new Event('brand')));
    for (const name of ['addEventListener','removeEventListener','dispatchEvent']) {
        const d=Object.getOwnPropertyDescriptor(globalThis,name);
        check(d.writable && d.configurable && d.enumerable);
        check(Function.prototype.toString.call(d.value).includes('[native code]'));
    }
    const old=addEventListener; globalThis.addEventListener=123;
    check(addEventListener===123); globalThis.addEventListener=old;
    self=7; check(globalThis.self===7);
    check(Object.getOwnPropertyDescriptor(globalThis,'self').writable);
    Object.defineProperty(globalThis,'self',{value:7,writable:true,configurable:true});
    check(self===7);
}
console.log('global events ok');
