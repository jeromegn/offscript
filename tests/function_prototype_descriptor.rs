use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn ordinary_function_prototypes_have_standard_attributes() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('function prototype descriptor');}
      function f(a,b){};
      var d=Object.getOwnPropertyDescriptor(f,'prototype');
      check(typeof d.value==='object' && d.writable && !d.enumerable && !d.configurable);
      var ctor=Object.getOwnPropertyDescriptor(f.prototype,'constructor');
      check(ctor.value===f && ctor.writable && !ctor.enumerable && ctor.configurable);
      var keys=Object.keys(f);for(var i=0;i<keys.length;i++) check(keys[i]!=='prototype');
      check(!(delete f.prototype));
      var replacement={}; f.prototype=replacement;check(f.prototype===replacement);
      var rejected=false;
      try { Object.defineProperty(f,'prototype',{enumerable:true}); } catch(e) { rejected=e instanceof TypeError; }
      check(rejected);
      function lacksPrototype(fn){
        check(!Object.prototype.hasOwnProperty.call(fn,'prototype'));
        var failed=false;try { new fn(); } catch(e) {failed=e instanceof TypeError;}check(failed);
      }
      var arrow=()=>{};lacksPrototype(arrow);
      async function af(){};lacksPrototype(af);
      var asyncArrow=async()=>{};lacksPrototype(asyncArrow);
      var asyncFunction=(async function(){}), asyncConstructor=asyncFunction.constructor;
      var asyncPrototype=asyncConstructor.prototype;
      check(asyncConstructor!==Function && asyncConstructor.name==='AsyncFunction' && asyncConstructor.length===1);
      check(Object.getPrototypeOf(asyncConstructor)===Function);
      check(Object.getPrototypeOf(asyncPrototype)===Function.prototype);
      check(asyncPrototype.constructor===asyncConstructor);
      var asyncConstructorDescriptor=Object.getOwnPropertyDescriptor(asyncPrototype,'constructor');
      check(asyncConstructorDescriptor.value===asyncConstructor && !asyncConstructorDescriptor.writable &&
        !asyncConstructorDescriptor.enumerable && asyncConstructorDescriptor.configurable);
      check(Object.getPrototypeOf(asyncFunction)===asyncPrototype);
      check(Object.getPrototypeOf(asyncArrow)===asyncPrototype);
      var asyncObject = { async method() {} };
      var AsyncClass = class { async method() {} };
      check(Object.getPrototypeOf(asyncObject.method)===asyncPrototype);
      check(Object.getPrototypeOf(AsyncClass.prototype.method)===asyncPrototype);
      lacksPrototype(asyncObject.method);
      lacksPrototype(AsyncClass.prototype.method);
      check(Object.prototype.toString.call(asyncPrototype)==='[object AsyncFunction]');
      var asyncPrototypeDescriptor=Object.getOwnPropertyDescriptor(asyncConstructor,'prototype');
      check(asyncPrototypeDescriptor.value===asyncPrototype && !asyncPrototypeDescriptor.writable &&
        !asyncPrototypeDescriptor.enumerable && !asyncPrototypeDescriptor.configurable);
      var object={method(){},get value(){return 1;}};
      lacksPrototype(object.method);
      lacksPrototype(Object.getOwnPropertyDescriptor(object,'value').get);
      function* generator(){};
      var gd=Object.getOwnPropertyDescriptor(generator,'prototype');
      check(typeof gd.value==='object' && gd.writable && !gd.enumerable && !gd.configurable);
      var failed=false;try { new generator(); } catch(e) {failed=e instanceof TypeError;}check(failed);
      var bound=f.bind(null);check(!Object.prototype.hasOwnProperty.call(bound,'prototype'));
      var resolver;new Promise(function(resolve){resolver=resolve;});
      lacksPrototype(resolver);
      var length=Object.getOwnPropertyDescriptor(resolver,'length');
      check(length.value===1 && !length.writable && !length.enumerable && length.configurable);
      print('function prototype descriptor ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(),
            "function prototype descriptor ok\n", "optimize_bindings={optimize_bindings}");
    }
}
