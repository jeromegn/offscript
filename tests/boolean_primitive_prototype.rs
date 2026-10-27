use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn primitive_boolean_inherits_and_tostring_tag_getter_receives_box() {
    let source = r#"
      var n = 0; function check(v) { n++; if (!v) throw new Error('boolean prototype ' + n); }
      check((true).valueOf() === true && (false).toString() === 'false');
      var a = 'ex', b = 'tra', key = a + b;
      Boolean.prototype.extra = 'inherited';
      check((true).extra === 'inherited' && (false)[key] === 'inherited');
      var custom = Symbol('custom'); Boolean.prototype[custom] = 42;
      check((true)[custom] === 42 && (false)[custom] === 42);
      var receiver, observed;
      Object.defineProperty(Boolean.prototype, 'fromGetter', {configurable:true, get:function() { 'use strict'; receiver=this; return 7; }});
      check((true).fromGetter === 7 && receiver === true);
      var t = 'from', u = 'Getter', getterKey = t + u;
      check((false)[getterKey] === 7 && receiver === false);
      Boolean.prototype[Symbol.toStringTag] = 'Tagged';
      check(Object.prototype.toString.call(true) === '[object Tagged]');
      check(Object.prototype.toString.call(false) === '[object Tagged]');
      function checkBox(proto, primitive) {
        var original = Object.getOwnPropertyDescriptor(proto, Symbol.toStringTag);
        observed = undefined;
        Object.defineProperty(proto, Symbol.toStringTag, {configurable:true, get:function() { 'use strict'; observed=this; return 'Checked'; }});
        check(Object.prototype.toString.call(primitive) === '[object Checked]');
        check(typeof observed === 'object' && observed.valueOf() === primitive);
        if (original === undefined) delete proto[Symbol.toStringTag];
        else Object.defineProperty(proto, Symbol.toStringTag, original);
      }
      checkBox(Boolean.prototype, true);
      checkBox(Number.prototype, 3);
      checkBox(String.prototype, 'abc');
      var symbol = Symbol('x'); checkBox(Symbol.prototype, symbol);
      checkBox(BigInt.prototype, 7n);
      var marker = {}, count = 0;
      Object.defineProperty(Boolean.prototype, Symbol.toStringTag, {configurable:true, get:function() { count++; throw marker; }});
      var threw = false; try { Object.prototype.toString.call(true); } catch(e) { threw = e === marker; }
      check(threw && count === 1);
      check(Object.prototype.toString.call(null) === '[object Null]');
      check(Object.prototype.toString.call(undefined) === '[object Undefined]' && count === 1);
      print('boolean prototype ok');
    "#;
    for optimize_lookups in [true, false] {
        let options = JavascriptOptions { optimize_lookups, ..Default::default() };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "boolean prototype ok\n");
    }
}
