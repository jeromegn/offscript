use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn symbol_boxing_uses_intrinsic_prototype_without_own_constructor() {
    let source = r#"
      var n = 0; function check(v) { n++; if (!v) throw new Error('symbol boxing ' + n); }
      var SavedSymbol = Symbol, proto = Symbol.prototype, symbol = Symbol('x');
      var desc = Object.getOwnPropertyDescriptor(proto, 'constructor');
      check(desc.value === SavedSymbol && desc.writable && !desc.enumerable && desc.configurable);
      var box = Object(symbol);
      check(typeof box === 'object' && Object.getPrototypeOf(box) === proto);
      check(box.valueOf() === symbol && box.constructor === SavedSymbol);
      check(!Object.prototype.hasOwnProperty.call(box, 'constructor'));
      check(Object.getOwnPropertyNames(box).length === 0);
      check(Object.prototype.toString.call(box) === '[object Symbol]');
      Object.preventExtensions(box);
      check(!Object.isExtensible(box));
      check(Reflect.set(box, 'constructor', 42) === false);
      check(box.constructor === SavedSymbol && !Object.prototype.hasOwnProperty.call(box, 'constructor'));
      Symbol = function() { throw new Error('wrong Symbol constructor'); };
      var second = Object(symbol);
      check(Object.getPrototypeOf(second) === proto && second.constructor === SavedSymbol);
      check(!Object.prototype.hasOwnProperty.call(second, 'constructor'));
      print('symbol boxing ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "symbol boxing ok\n");
}
