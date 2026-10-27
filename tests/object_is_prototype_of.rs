use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn prototype_walk_receiver_order_and_builtin_metadata() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('isPrototypeOf '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var method=Object.prototype.isPrototypeOf;
      check(!method.call(null,1) && !method.call(undefined,null) && !method.call(null,Symbol()));
      check(typeError(function(){method.call(null,{});}) && typeError(function(){method.call(undefined,{});}));
      var root={}, middle=Object.create(root), leaf=Object.create(middle);
      check(root.isPrototypeOf(leaf) && middle.isPrototypeOf(leaf) && !leaf.isPrototypeOf(leaf));
      check(!leaf.isPrototypeOf(root) && !root.isPrototypeOf(root));
      check(typeError(function(){Object.setPrototypeOf(root,leaf);}) && root.isPrototypeOf(leaf));
      Object.defineProperty(leaf,'__proto__',{get:function(){throw new Error('user getter');}});
      check(root.isPrototypeOf(leaf));
      var other={}; Object.setPrototypeOf(middle,other);
      check(!root.isPrototypeOf(leaf) && other.isPrototypeOf(leaf)); Object.setPrototypeOf(middle,root);
      Object.setPrototypeOf(leaf,root); check(root.isPrototypeOf(leaf) && !middle.isPrototypeOf(leaf));
      Object.setPrototypeOf(leaf,null); check(!root.isPrototypeOf(leaf));
      check(Object.prototype.isPrototypeOf([]) && Array.prototype.isPrototypeOf([]));
      check(Function.prototype.isPrototypeOf(function(){}) && Object.prototype.isPrototypeOf(new Uint8Array(1)));
      function* gen(){} function args(){return arguments;}
      var kinds=[{},[],function(){},args(),Promise.resolve(1),gen(),new Uint8Array(1)];
      for(var i=0;i<kinds.length;i++){
        var target=kinds[i], parent={}; Object.setPrototypeOf(target,parent);
        check(method.call(parent,target) && method.call(target,Object.create(target)));
      }
      check(method.call(globalThis,Object.create(globalThis)));
      check(!method.call(1,{}) && !method.call('x',{}) && !method.call(true,{}));
      var d=Object.getOwnPropertyDescriptor(Object.prototype,'isPrototypeOf');
      check(d.value===method && d.writable && !d.enumerable && d.configurable);
      check(method.name==='isPrototypeOf' && method.length===1 && typeError(function(){new method({});}));
      print('isPrototypeOf ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_lookups: optimized,
            optimize_call_arguments: optimized,
            ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "isPrototypeOf ok\n");
    }
}
