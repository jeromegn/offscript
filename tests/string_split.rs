use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_split_observes_protocol_coercions_and_utf16() {
    let source = r#"
      function check(ok, name) { if (!ok) throw new Error('split: ' + name); }
      function equal(actual, expected) {
        if (actual.length !== expected.length) return false;
        for (var i=0;i<actual.length;i++) if (actual[i] !== expected[i]) return false;
        return true;
      }
      var split = String.prototype.split;
      var d = Object.getOwnPropertyDescriptor(String.prototype, 'split');
      check(split.name === 'split' && split.length === 2 && d.writable && !d.enumerable && d.configurable, 'metadata');
      var constructorError = false; try { new split(); } catch(e) { constructorError = e instanceof TypeError; }
      check(constructorError, 'not constructor');
      check(equal('a,,b,'.split(','), ['a','','b','']), 'empty segments');
      check(equal('abc'.split(''), ['a','b','c']), 'empty separator');
      check(equal(''.split(''), []) && equal(''.split('x'), ['']), 'empty input');
      check(equal('abc'.split(), ['abc']) && equal('abc'.split(undefined, 0), []), 'undefined separator');
      check(equal('a,b,c'.split(',', 2), ['a','b']) && equal('a,b'.split(',', -1), ['a','b']), 'uint32 limit');
      check(equal('xundefinedy'.split(undefined), ['xundefinedy']), 'undefined is special');
      var pair='\ud83d\ude00'; var units=pair.split('');
      check(units.length === 2 && units[0].charCodeAt(0) === 0xd83d && units[1].charCodeAt(0) === 0xde00, 'UTF-16 code units');
      var trace='', receiver={toString:function(){trace+='r';return 'a,b';}},
        separator={toString:function(){trace+='s';return ',';}},
        limit={valueOf:function(){trace+='l';return 0;}};
      check(equal(split.call(receiver,separator,limit), []) && trace==='rls', 'ordered coercions even with zero limit');
      var token={}, argument={}, called=false, rawLimit={};
      var protocol={}; protocol[Symbol.split]=function(value, max) {
        called=this===protocol && value===argument && max===rawLimit; return token;
      };
      check(split.call(argument, protocol, rawLimit)===token && called, 'protocol receives raw arguments and receiver');
      protocol[Symbol.split]=4;
      var rejected=false; try { split.call(argument,protocol); } catch(e) { rejected=e instanceof TypeError; }
      check(rejected, 'noncallable protocol');
      var untouched=0;
      Object.defineProperty(String.prototype, Symbol.split, {configurable:true,get:function(){untouched++;return function(){return token;};}});
      check(equal('a,b'.split(','), ['a','b']) && untouched===0, 'primitive separator ignores protocol');
      delete String.prototype[Symbol.split];
      Object.defineProperty(Array.prototype, '0', {configurable:true,set:function(){throw new Error('setter');}});
      var result='a,b'.split(','); delete Array.prototype[0];
      check(equal(result, ['a','b']), 'own data properties bypass inherited setters');
      print('string split ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "string split ok\n");
}
