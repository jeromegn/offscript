// Original descriptor/identity regression; no external assembler or suite code.
function check(x,m){if(!x)throw Error(m)}
if(typeof WebAssembly.Global.prototype.type==='function'){
 for(const value of ['i32','i64','f32','f64','externref','funcref']){
  const g=new WebAssembly.Global({value,mutable:true});const a=g.type(),b=g.type();
  check(a!==b&&a.value===value&&a.mutable===true,'global type');
  check(Object.keys(a).join(',')==='mutable,value','key order');a.value='bad';check(g.type().value===value,'independent type');
 }
 const m=new WebAssembly.Memory({minimum:1,maximum:3});m.grow(1);check(m.type().minimum===2&&m.type().maximum===3,'current memory limit');
 const t=new WebAssembly.Table({minimum:1,maximum:3,element:'funcref'});t.grow(1);check(t.type().minimum===2&&t.type().element==='funcref','table type');
 const tag=new WebAssembly.Tag({parameters:['i32','externref']});check(tag.type().parameters.join(',')==='i32,externref','tag type');
 for(const C of [WebAssembly.Memory,WebAssembly.Table]){let bad=false;try{new C({minimum:0,initial:0,element:'funcref'})}catch(e){bad=e instanceof TypeError}check(bad,'ambiguous minimum')}
}
const moduleParent=Object.getPrototypeOf(WebAssembly.Module);
if(moduleParent===Function.prototype){
 check(Object.getPrototypeOf(WebAssembly.Module.prototype)===Object.prototype,'core module prototype');
}else{
 check(moduleParent.name==='AbstractModuleSource'&&Object.getPrototypeOf(WebAssembly.Module.prototype)===moduleParent.prototype,'source-phase module prototype');
}
console.log('resource reflection aliases true');
