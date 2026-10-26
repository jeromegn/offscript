use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn concise_methods_and_accessors_are_not_constructors() {
    let source = r#"
      function check(value) { if (!value) throw new Error('method constructibility'); }
      var args = 0;
      function argument() { args++; return 1; }
      function rejects(fn) {
        try { new fn(argument()); } catch (error) { return error instanceof TypeError; }
        return false;
      }
      var key = Symbol('method');
      var obj = {
        method() { return this; }, ['computed']() { return 2; }, [key]() { return 3; },
        get x() { return 4; }, set x(value) {},
        get ['y']() { return 5; }, set ['y'](value) {},
        field: function(v) { this.v = v; }
      };
      var x = Object.getOwnPropertyDescriptor(obj, 'x');
      var y = Object.getOwnPropertyDescriptor(obj, 'y');
      check(rejects(obj.method) && rejects(obj.computed) && rejects(obj[key]));
      check(rejects(x.get) && rejects(x.set) && rejects(y.get) && rejects(y.set));
      check(rejects(obj.method.bind(null)) && args === 8);
      check(obj.method() === obj && obj.computed() === 2 && obj[key]() === 3 && obj.x === 4 && obj.y === 5);
      check((new obj.field(9)).v === 9);
      class C {
        method() { return 6; }
        static method() { return 8; }
        get x() { return 9; } set x(value) {}
        static get y() { return 10; } static set y(value) {}
      }
      var cx = Object.getOwnPropertyDescriptor(C.prototype, 'x');
      var cy = Object.getOwnPropertyDescriptor(C, 'y');
      check(rejects(C.prototype.method) && rejects(C.method));
      check(rejects(cx.get) && rejects(cx.set) && rejects(cy.get) && rejects(cy.set));
      check(args === 14 && (new C()).method() === 6 && C.method() === 8);
      print('method constructibility ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "method constructibility ok\n");
}
