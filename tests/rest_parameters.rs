use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn rest_parameters_collect_arguments_per_function_form() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error(message);
      }

      function collect(head, ...tail) { return [head, tail.length, tail[0], tail[1]]; }
      var collected = collect('head', 'one', 'two');
      check(collected.join('|') === 'head|2|one|two', 'function rest argument count and values');
      check(collect.length === 1, 'rest parameter is excluded from function length');

      var arrow = (head, ...tail) => [head, tail.length, tail[0], tail[1]].join('|');
      check(arrow('a', 'b', 'c') === 'a|2|b|c', 'arrow rest parameters');

      var objectMethods = {
        collect(head, ...tail) { return [head, tail.length, tail[0], tail[1]].join('|'); }
      };
      check(objectMethods.collect('m', 'n', 'o') === 'm|2|n|o', 'object method rest parameters');

      class Holder {
        collect(head, ...tail) { return [head, tail.length, tail[0], tail[1]].join('|'); }
      }
      check(new Holder().collect('c', 'd', 'e') === 'c|2|d|e', 'class method rest parameters');

      function defaultBeforeRest(head = 'default', ...tail) {
        return [head, tail.length, tail.join(',')].join('|');
      }
      check(defaultBeforeRest(undefined, 'x', 'y') === 'default|2|x,y', 'rest after default parameter');
      check(defaultBeforeRest('given', 'z') === 'given|1|z', 'rest after supplied default parameter');

      function arrayPattern(...[first, second, ...tail]) {
        return [first, second, tail.length, tail[0]].join('|');
      }
      check(arrayPattern('p', 'q', 'r', 's') === 'p|q|2|r', 'array binding pattern on rest parameter');

      function objectPattern(...{length}) { return length; }
      check(objectPattern('u', 'v', 'w') === 3, 'object binding pattern on rest parameter');

      function* generated(...items) {
        yield items.length;
        yield items[1];
      }
      var iterator = generated('g', 'h', 'i');
      check(iterator.next().value === 3 && iterator.next().value === 'h', 'generator rest parameter');

      async function asynchronous(...items) { return items.length + ':' + items[0]; }
      asynchronous('async', 'tail').then(function (result) {
        check(result === '2:async', 'async function rest parameter');
        print('rest parameters ok');
      });

    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "rest parameters ok\n"
    );
}

#[test]
fn rest_parameter_array_is_fresh_and_independent_of_arguments() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error(message);
      }

      function capture(...items) { return items; }
      var empty = capture();
      empty.push('only this call');
      check(empty.length === 1 && capture().length === 0, 'each call gets a fresh rest array');

      function separate(...items) {
        var count = arguments.length;
        items[0] = 'rest';
        var argumentsUnchanged = arguments[0] === 'first';
        arguments[1] = 'arguments';
        return count === 2 && argumentsUnchanged && items[1] === 'second';
      }
      check(separate('first', 'second'), 'rest array does not alias arguments in either direction');

      print('rest parameter isolation ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "rest parameter isolation ok\n"
    );
}
