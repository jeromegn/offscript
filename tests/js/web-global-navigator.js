function check(x){if(!x)throw Error('navigator userAgent')}
check(typeof navigator==='object' && typeof navigator.userAgent==='string');
const ferro=typeof JAWSM==='object';
if(ferro)check(Object.prototype.toString.call(navigator)==='[object Navigator]');
const proto=Object.getPrototypeOf(navigator);
const d=Object.getOwnPropertyDescriptor(proto,'userAgent');
check(typeof d.get==='function' && d.set===undefined && d.enumerable && d.configurable);
if(ferro){
 check(navigator.userAgent==='Ferroscript');
 check(Function.prototype.toString.call(d.get).includes('[native code]'));
 let invalid=false;try{d.get.call({})}catch(e){invalid=e instanceof TypeError}check(invalid);
 JAWSM.setUserAgent('Example/1.2');check(navigator.userAgent==='Example/1.2');
 JAWSM.setUserAgent("!#$%&'*+-.^_`|~");check(navigator.userAgent==="!#$%&'*+-.^_`|~");
 for(const bad of ['', 'two products', 'Example (comment)', 'é', 'a/', '/a', 'a/b/c', 'a\nb']){
  invalid=false;try{JAWSM.setUserAgent(bad)}catch(e){invalid=e instanceof TypeError}check(invalid);
 }
 JAWSM.setUserAgent('Ferroscript');
 const original=navigator;globalThis.navigator={userAgent:'replacement'};
 check(navigator.userAgent==='replacement');globalThis.navigator=original;
 const globalDescriptor=Object.getOwnPropertyDescriptor(globalThis,'navigator');check(globalDescriptor.writable&&globalDescriptor.configurable);
}
console.log('navigator ok');
