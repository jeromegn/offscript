use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn boolean_wrappers_methods_and_intrinsic_prototype() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('boolean ' + step); }
      function typeError(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      var t = Boolean.prototype.toString, v = Boolean.prototype.valueOf;
      check(t.call(true) === 'true' && t.call(false) === 'false');
      check(v.call(true, false) === true && v.call(false, true) === false);
      var wrapped = new Boolean(true), falsy = new Boolean(false);
      check(t.call(wrapped, false) === 'true' && v.call(wrapped, false) === true);
      check(t.call(falsy, true) === 'false' && v.call(falsy, true) === false);
      check(Boolean.prototype.valueOf() === false && Boolean.prototype.toString() === 'false');
      check(Object.prototype.toString.call(wrapped) === '[object Boolean]' && Object.prototype.toString.call(Boolean.prototype) === '[object Boolean]');
      check(Object.prototype.toString.call(Object.create(Boolean.prototype)) === '[object Object]');
      check(typeError(function(){ v.call({}); }) && typeError(function(){ t.call(1); }));
      check(typeError(function(){ v.call(null); }) && typeError(function(){ t.call(undefined); }));
      check(typeError(function(){ v.call(Object.create(Boolean.prototype)); }) && typeError(function(){ t.call(new Number(1)); }));
      check(typeError(function(){ new t(); }) && typeError(function(){ new v(); }));
      check(Boolean() === false && Boolean(0) === false && Boolean('') === false && Boolean({}) === true);
      check(!Object.hasOwn(wrapped, 'constructor') && wrapped.constructor === Boolean && Boolean.prototype.constructor === Boolean);
      var desc = Object.getOwnPropertyDescriptor(Boolean.prototype, 'constructor');
      check(desc.writable && !desc.enumerable && desc.configurable);
      check(Boolean.name === 'Boolean' && Boolean.length === 1 && t.name === 'toString' && t.length === 0 && v.name === 'valueOf' && v.length === 0);
      desc = Object.getOwnPropertyDescriptor(Boolean.prototype, 'toString');
      check(desc.writable && !desc.enumerable && desc.configurable);
      desc = Object.getOwnPropertyDescriptor(t, 'name'); check(!desc.writable && !desc.enumerable && desc.configurable);
      desc = Object.getOwnPropertyDescriptor(t, 'length'); check(!desc.writable && !desc.enumerable && desc.configurable);
      var saved = Boolean; Boolean = function() { throw new Error('overridden'); };
      var boxed = Object(true); check(v.call(boxed) === true && Object.getPrototypeOf(boxed) === saved.prototype && !Object.hasOwn(boxed, 'constructor'));
      Boolean = saved;
      print('boolean wrappers ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "boolean wrappers ok\n"
        );
    }
}
