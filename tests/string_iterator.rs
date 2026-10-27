use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_iterator_yields_code_points_and_enforces_its_brand() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var low = '\ud834', high = '\udf06', pair = low + high;
      var input = 'a' + pair + 'b' + low;
      var iterator = input[Symbol.iterator]();
      var values = [];
      var step;
      while (!(step = iterator.next()).done) values.push(step.value);
      check(values.length === 4, 'code point count');
      check(values[0] === 'a' && values[1] === pair && values[2] === 'b' && values[3] === low, 'UTF-16 code point boundaries');
      check(iterator.next().done && iterator.next().value === undefined, 'exhaustion is stable');

      var boxed = new String(pair);
      check(boxed[Symbol.iterator]().next().value === pair, 'boxed string receiver');
      var order = '', receiver = {};
      receiver[Symbol.toPrimitive] = function (hint) { order += hint; return pair; };
      check(String.prototype[Symbol.iterator].call(receiver).next().value === pair && order === 'string', 'receiver ToString conversion');
      var prototype = Object.getPrototypeOf(input[Symbol.iterator]());
      check(prototype === Object.getPrototypeOf(pair[Symbol.iterator]()), 'shared iterator prototype');
      check(prototype[Symbol.iterator]() === prototype, 'iterator identity method');
      check(prototype.next.name === 'next' && prototype.next.length === 0, 'next metadata');
      check(Object.prototype.toString.call(input[Symbol.iterator]()) === '[object String Iterator]', 'iterator tag');
      var iteratorMethod = String.prototype[Symbol.iterator];
      var iteratorDescriptor = Object.getOwnPropertyDescriptor(String.prototype, Symbol.iterator);
      check(iteratorMethod.name === '[Symbol.iterator]' && iteratorMethod.length === 0, 'iterator method metadata');
      check(iteratorDescriptor.value === iteratorMethod && iteratorDescriptor.writable && !iteratorDescriptor.enumerable && iteratorDescriptor.configurable, 'iterator method descriptor');

      var detached = Object.create(iterator), threw = false;
      try { detached.next(); } catch (error) { threw = error instanceof TypeError; }
      check(threw, 'forged iterator must fail its brand check');
      threw = false;
      try { prototype.next.call({}); } catch (error) { threw = error instanceof TypeError; }
      check(threw, 'next rejects objects without iterator state');
      threw = false;
      try { String.prototype[Symbol.iterator].call(null); } catch (error) { threw = error instanceof TypeError; }
      check(threw, 'null receiver');
      threw = false;
      try { String.prototype[Symbol.iterator].call(Symbol('x')); } catch (error) { threw = error instanceof TypeError; }
      check(threw, 'Symbol receiver ToString conversion');
      print('string iterator ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "string iterator ok\n"
    );
}
