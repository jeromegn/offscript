use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_loop_state_saves_initialized_block_scope() {
    let source = r#"
      const values = [1, 2, 3];
      function* explicit(items) {
        const iterator = items[Symbol.iterator]();
        while (true) {
          const step = iterator.next();
          if (step.done) return step.value;
          yield step.value;
        }
      }
      const it = explicit(values);
      const observed = [it.next().value, it.next().value, it.next().value];
      const done = it.next();
      if (observed.join(',') !== '1,2,3' || done.done !== true || done.value !== undefined)
        throw new Error('explicit iterator loop yielded or completed incorrectly');
      print('generator explicit loop ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator explicit loop ok\n"
    );
}

#[test]
fn generator_nested_scope_loop_restores_scope_after_resume() {
    let source = r#"
      function* values() {
        const result = [];
        while (result.length < 2) {
          {
            const item = result.length + 10;
            yield item;
            result.push(item);
          }
        }
        return result.length;
      }
      const it = values();
      const first = it.next();
      const second = it.next();
      const done = it.next();
      if (first.value !== 10 || second.value !== 11 || done.value !== 2 || !done.done)
        throw new Error('nested lexical scope was not restored across loop suspension');
      print('generator nested loop scope ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator nested loop scope ok\n"
    );
}

#[test]
fn generator_throw_before_nested_block_keeps_outer_scope() {
    let source = r#"
      function* values() {
        const result = [];
        while (result.length < 2) {
          const outer = result.length + 30;
          try {
            throw 'skip nested block';
            {
              const inner = -1;
              yield inner;
            }
          } catch (error) {
            if (error !== 'skip nested block') throw error;
            yield outer;
          }
          result.push(outer);
        }
        return result.join(',');
      }
      const it = values();
      const first = it.next();
      const second = it.next();
      const done = it.next();
      if (first.value !== 30 || second.value !== 31 || done.value !== '30,31' || !done.done)
        throw new Error('throw before nested block changed the outer lexical scope');
      print('generator throw scope ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator throw scope ok\n"
    );
}

#[test]
fn async_loop_scope_restores_after_await() {
    let source = r#"
      async function run() {
        const result = [];
        while (result.length < 2) {
          {
            const item = result.length + 20;
            await Promise.resolve();
            result.push(item);
          }
        }
        return result.join(',');
      }
      run().then(function(value) {
        if (value !== '20,21') throw new Error('async lexical loop scope changed');
        print('async loop scope ok');
      }, function(error) { throw error; });
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async loop scope ok\n"
    );
}
