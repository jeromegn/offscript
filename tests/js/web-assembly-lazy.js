// First touch after mutation must still use the realm's native primordials.
var bytes = new Uint8Array([0,97,115,109,1,0,0,0]);
var O=Object, W=WeakMap, M=Map, J=JSON, E=Error, T=TypeError, R=RangeError;
var create=O.create,define=O.defineProperty,setProto=O.setPrototypeOf,descriptor=O.getOwnPropertyDescriptor,freeze=O.freeze,parse=J.parse;
var wg=W.prototype.get,ws=W.prototype.set;
function poison(){throw new E('poisoned global intrinsic')}
var checks;
try {
 O.create=poison;O.defineProperty=poison;O.setPrototypeOf=poison;O.getOwnPropertyDescriptor=poison;O.freeze=poison;J.parse=poison;
 W.prototype.get=poison;W.prototype.set=poison;
 globalThis.WeakMap=poison;globalThis.Map=poison;globalThis.Error=poison;globalThis.TypeError=poison;globalThis.RangeError=poison;
 // Standalone names policy needs the literal name, without touching it early.
 var key='WebAssembly',wa=globalThis[key];
 var module=new wa.Module(bytes),instance=new wa.Instance(module);
 var bad=false;try{new wa.Module(new Uint8Array([1]))}catch(e){bad=e instanceof wa.CompileError&&e instanceof E}
 checks=[wa.validate(bytes),O.keys(instance.exports).length===0,bad,typeof wa.Instance];
} finally {
 O.create=create;O.defineProperty=define;O.setPrototypeOf=setProto;O.getOwnPropertyDescriptor=descriptor;O.freeze=freeze;J.parse=parse;
 W.prototype.get=wg;W.prototype.set=ws;
 globalThis.WeakMap=W;globalThis.Map=M;globalThis.Error=E;globalThis.TypeError=T;globalThis.RangeError=R;
}
console.log('lazy',checks.join(' '));
