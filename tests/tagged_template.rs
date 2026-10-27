use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn template_sites_are_frozen_cached_and_preserve_evaluation_order() {
    let source = r#"
      var n = 0; function check(v) { n++; if (!v) throw new Error('tagged template check ' + n); }
      function identity(t) { return t; }
      function site() { return identity`a${1}b`; }
      var first = site(); check(first === site());
      check(first[0] === 'a' && first[1] === 'b' && first.raw[0] === 'a' && first.raw[1] === 'b');
      check(identity`same` !== identity`same`);
      function make() { return function() { return identity`closure`; }; }
      var a = make(), b = make(); check(a() === b());
      var raw = identity`\\n\u0061`, bad = identity`\unicode`;
      check(raw[0] === '\\na' && raw.raw[0] === '\\\\n\\u0061');
      check(bad[0] === undefined && bad.raw[0] === '\\unicode');
      check(String.raw`123\u0065` === '123\\u0065');
      check(Object.isFrozen(first) && Object.isFrozen(first.raw));
      var rawDesc = Object.getOwnPropertyDescriptor(first, 'raw'), itemDesc = Object.getOwnPropertyDescriptor(first, '0');
      var lenDesc = Object.getOwnPropertyDescriptor(first, 'length');
      check(rawDesc.value === first.raw && !rawDesc.writable && !rawDesc.enumerable && !rawDesc.configurable);
      check(!itemDesc.writable && itemDesc.enumerable && !itemDesc.configurable);
      check(!lenDesc.writable && !lenDesc.enumerable && !lenDesc.configurable);
      var trace = '', receiver = {}, marker = {};
      Object.defineProperty(receiver, 'tag', {get:function() {trace += 'g'; return function(t, x) {check(this === receiver); trace += 'c'; return t[0] + x + t[1];};}});
      function substitution() {trace += 's'; return 'X';}
      check(receiver.tag`a${substitution()}b` === 'aXb' && trace === 'gsc');
      trace = ''; var notCallable = {tag: 1}, threw = false;
      try { notCallable.tag`${substitution()}`; } catch(e) { threw = e instanceof TypeError; }
      check(threw && trace === 's');
      Object.defineProperty(receiver, 'bad', {get:function() {throw marker;}});
      trace = ''; threw = false; try { receiver.bad`${substitution()}`; } catch(e) { threw = e === marker; }
      check(threw && trace === '');
      Object.defineProperty(Array.prototype, '0', {configurable:true, set:function() {throw marker;}});
      var poisoned = identity`ok`; delete Array.prototype[0]; check(poisoned[0] === 'ok');
      print('tagged templates ok');
    "#;
    for optimize_lookups in [true, false] {
        let options = JavascriptOptions { optimize_lookups, ..Default::default() };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "tagged templates ok\n");
    }
}

#[test]
fn tagged_template_newlines_are_normalized_in_raw_and_cooked() {
    let source = "function tag(t){ return t; } var t = tag`a\r\nb`; if (t[0] !== 'a\\nb' || t.raw[0] !== 'a\\nb') throw new Error('newline'); print('newline ok');";
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "newline ok\n");
}
