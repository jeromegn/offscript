use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bound_functions_forward_calls_and_construction() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('bound ' + step); }
      function typeError(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function F(a,b,c) { this.args = a + ',' + b + ',' + c; this.nt = new.target; }
      var receiver = {}, ignored = {}, bound = F.bind(receiver, 'a', 'b');
      check(bound('c') === undefined && receiver.args === 'a,b,c' && receiver.nt === undefined);
      bound.call(ignored, 'd'); check(receiver.args === 'a,b,d' && ignored.args === undefined);
      var x = new bound('c');
      check(x.args === 'a,b,c' && x.nt === F && x instanceof F && x instanceof bound);
      check(Object.getPrototypeOf(x) === F.prototype && !bound.hasOwnProperty('prototype'));
      bound.prototype = {}; var y = new bound('d'); check(Object.getPrototypeOf(y) === F.prototype);
      var nested = bound.bind(ignored, 'e'); var z = new nested();
      check(z.args === 'a,b,e' && z.nt === F && z instanceof F && z instanceof bound && z instanceof nested);
      var later = {}; F.prototype = later; check(Object.getPrototypeOf(new bound('f')) === later);
      var boundArray = Uint8Array.bind(null, 3), view = new boundArray();
      check(view instanceof Uint8Array && view instanceof boundArray && view.length === 3 && view[0] === 0);
      var arr = () => 1, nonctor = arr.bind(null); check(nonctor() === 1 && typeError(function() { new nonctor(); }));
      check(typeError(function() { Function.prototype.bind.call(3); }));
      function R() { return {chosen: 1}; } var explicit = new (R.bind(null))(); check(explicit.chosen === 1);
      var target = function(a,b,c) {}; Object.defineProperty(target, 'length', {value: 3, configurable: true}); Object.defineProperty(target, 'name', {value: 'target', configurable: true}); var b = target.bind(null, 1);
      check(b.length === 2 && b.name === 'bound target');
      check(!Object.getOwnPropertyDescriptor(b, 'length').writable && !Object.getOwnPropertyDescriptor(b, 'length').enumerable && Object.getOwnPropertyDescriptor(b, 'length').configurable);
      var order = '';
      Object.defineProperty(target, 'length', {get: function() {order += 'l'; return 3.5;}, configurable: true});
      Object.defineProperty(target, 'name', {get: function() {order += 'n'; return 42;}, configurable: true});
      var observed = target.bind(null, 1, 2); check(order === 'ln' && observed.length === 1 && observed.name === 'bound ');
      var sentinel = {}; Object.defineProperty(target, 'length', {get: function() {throw sentinel;}, configurable: true});
      var caught; try { target.bind(null); } catch (e) { caught = e; } check(caught === sentinel);
      print('bound construction ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups,
                optimize_call_arguments: optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "bound construction ok\n"
        );
    }
}
