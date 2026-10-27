use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn string_raw_orders_getters_and_materializes_only_needed_pieces() {
    let source = r#"
      var n = 0; function check(v) { n++; if (!v) throw new Error('String.raw check ' + n); }
      check(String.raw({raw: []}) === '');
      check(String.raw({raw: ['only']}, 'unused') === 'only');
      check(String.raw({raw: ['only']}, Symbol('unused')) === 'only');
      check(String.raw({raw: ['a', 'b', 'c']}, 1, 2, 3) === 'a1b2c');
      check(String.raw({raw: ['a', 'b', 'c']}) === 'abc');
      check(String.raw({raw: ['a','b','c','d','e','f','g','h']}, 1,2,3,4,5,6,7) === 'a1b2c3d4e5f6g7h');
      check(String.raw({raw: 'abc'}, '-', '+') === 'a-b+c');
      check(String.raw({raw: ['\ud800', '\udc00']}, 'x') === '\ud800x\udc00');
      check(String.raw({raw: {length:-1}}) === '' && String.raw({raw: {length:NaN}}) === '');
      var trace = '', raw = {}, template = {}, marker = {};
      Object.defineProperty(template, 'raw', {get:function() {trace += 'r'; return raw;}});
      Object.defineProperty(raw, 'length', {get:function() {trace += 'l'; return 2;}});
      Object.defineProperty(raw, '0', {get:function() {trace += '0'; return {toString:function(){trace += 'a'; return '';}};}});
      Object.defineProperty(raw, '1', {get:function() {trace += '1'; return {toString:function(){trace += 'b'; return 'B';}};}});
      var sub = {toString:function() {trace += 's'; return 'S';}};
      check(String.raw(template, sub) === 'SB' && trace === 'rl0as1b');
      var mutable = ['a', 'old'], edit = {toString:function() {mutable[1] = 'new'; return '!';}};
      check(String.raw({raw:mutable}, edit) === 'a!new');
      var huge = {length: 9007199254740991};
      Object.defineProperty(huge, '0', {get:function() { throw marker; }});
      var threw = false; try { String.raw({raw: huge}); } catch(e) { threw = e === marker; } check(threw);
      var zero = {length:0}; Object.defineProperty(zero, '0', {get:function() { throw marker; }});
      check(String.raw({raw:zero}, sub) === '');
      threw = false; try { String.raw(null); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { String.raw({raw:null}); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { String.raw({raw:['a','b']}, Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var fn = String.raw, desc = Object.getOwnPropertyDescriptor(String, 'raw');
      check(fn.name === 'raw' && fn.length === 1 && desc.value === fn && desc.writable && !desc.enumerable && desc.configurable);
      threw = false; try { new fn(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      print('String.raw ok');
    "#;
    for optimize_lookups in [true, false] {
        let options = JavascriptOptions { optimize_lookups, ..Default::default() };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "String.raw ok\n");
    }
}
