use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn string_wrapper_methods_and_empty_constructor() {
    let source = r#"
      var n = 0;
      function check(v) { n++; if (!v) throw new Error('string wrapper check ' + n); }
      check(String() === '' && String(undefined) === 'undefined');
      check(new String().toString() === '' && new String(undefined).toString() === 'undefined');
      check(String.prototype.toString() === '' && String.prototype.valueOf() === '');
      check(String.prototype.length === 0);
      check('abc'.length === 3 && 'abc'['length'] === 3 && ('a' + 'bc').length === 3);
      var keyParts = ['len', 'gth'], dynamicKey = keyParts[0] + keyParts[1], tail = 'bc', dynamicText = 'a' + tail;
      check('abc'[dynamicKey] === 3 && dynamicText[dynamicKey] === 3 && String.prototype[dynamicKey] === 0);
      var primitiveLength = Object.getOwnPropertyDescriptor('abc', 'length');
      check(primitiveLength.value === 3 && !primitiveLength.writable && !primitiveLength.enumerable && !primitiveLength.configurable);
      var d = Object.getOwnPropertyDescriptor(String.prototype, 'length');
      check(d.value === 0 && !d.writable && !d.enumerable && !d.configurable);
      check(String.prototype.toString.call('abc') === 'abc');
      check(String.prototype.valueOf.call(new String('abc')) === 'abc');
      var objectValueOf = Object.prototype.valueOf, wrapper = new String('abc');
      var objectMethodDesc = Object.getOwnPropertyDescriptor(Object.prototype, 'valueOf');
      check(objectValueOf.name === 'valueOf' && objectValueOf.length === 0);
      check(objectMethodDesc.value === objectValueOf && objectMethodDesc.writable && !objectMethodDesc.enumerable && objectMethodDesc.configurable);
      var objectLengthDesc = Object.getOwnPropertyDescriptor(objectValueOf, 'length');
      check(!objectLengthDesc.writable && !objectLengthDesc.enumerable && objectLengthDesc.configurable);
      var constructorThrow = false; try { new objectValueOf(); } catch(e) { constructorThrow = e instanceof TypeError; } check(constructorThrow);
      check(objectValueOf.call(String.prototype) === String.prototype && objectValueOf.call(wrapper) === wrapper);
      check(Object.prototype.toString.call(String.prototype) === '[object String]');
      check(Object.prototype.toString.call(wrapper) === '[object String]');
      wrapper[Symbol.toStringTag] = 'Custom'; check(Object.prototype.toString.call(wrapper) === '[object Custom]');
      var stringBox = objectValueOf.call('abc');
      check(typeof stringBox === 'object' && String.prototype.valueOf.call(stringBox) === 'abc');
      var numberBox = objectValueOf.call(42), boolBox = objectValueOf.call(true);
      check(typeof numberBox === 'object' && Number.prototype.valueOf.call(numberBox) === 42);
      check(typeof boolBox === 'object' && Boolean.prototype.valueOf.call(boolBox) === true);
      var bigintBox = objectValueOf.call(42n);
      check(typeof bigintBox === 'object' && BigInt.prototype.valueOf.call(bigintBox) === 42n);
      var nullThrow = false; try { objectValueOf.call(null); } catch(e) { nullThrow = e instanceof TypeError; } check(nullThrow);
      var undefinedThrow = false; try { objectValueOf.call(undefined); } catch(e) { undefinedThrow = e instanceof TypeError; } check(undefinedThrow);
      var plain = {}, arr = []; check(objectValueOf.call(plain) === plain && objectValueOf.call(arr) === arr);
      var sym = Symbol('x'), symbolBox = objectValueOf.call(sym);
      check(typeof symbolBox === 'object' && Object.getPrototypeOf(symbolBox) === Symbol.prototype);
      check(Symbol.prototype.valueOf.call(symbolBox) === sym);
      check(!Object.prototype.hasOwnProperty.call(symbolBox, 'constructor'));
      check(!Object.prototype.hasOwnProperty.call(numberBox, 'constructor'));
      Object.preventExtensions(symbolBox);
      check(!Object.isExtensible(symbolBox) && Reflect.set(symbolBox, 'constructor', 9) === false);

      var names = ['toString', 'valueOf'], i = 0;
      while (i < names.length) {
        var fn = String.prototype[names[i]], desc = Object.getOwnPropertyDescriptor(String.prototype, names[i]);
        check(fn.name === names[i] && fn.length === 0);
        check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable);
        var nameDesc = Object.getOwnPropertyDescriptor(fn, 'name'), lenDesc = Object.getOwnPropertyDescriptor(fn, 'length');
        check(!nameDesc.writable && !nameDesc.enumerable && nameDesc.configurable);
        check(!lenDesc.writable && !lenDesc.enumerable && lenDesc.configurable);
        check(!Object.prototype.hasOwnProperty.call(fn, 'prototype'));
        var touched = 0, ignored = {valueOf:function() { touched++; return 1; }};
        check(fn.call('abc', ignored) === 'abc' && touched === 0);
        var threw = false; try { new fn(); } catch(e) { threw = e instanceof TypeError; } check(threw);
        threw = false; try { fn.call(null); } catch(e) { threw = e instanceof TypeError; } check(threw);
        threw = false; try { fn.call({toString:function(){touched++;return 'bad';}}); } catch(e) { threw = e instanceof TypeError; } check(threw && touched === 0);
        threw = false; try { fn.call(new Number(1)); } catch(e) { threw = e instanceof TypeError; } check(threw);
        threw = false; try { fn.call(new Boolean(true)); } catch(e) { threw = e instanceof TypeError; } check(threw);
        i++;
      }
      print('string wrappers ok');
    "#;
    for optimize_lookups in [true, false] {
        let options = JavascriptOptions { optimize_lookups, ..Default::default() };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "string wrappers ok\n");
    }
}
