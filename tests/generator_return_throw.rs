use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_return_and_throw_resume_through_finally() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var log = [];
      function* returning() {
        try { yield 'pause'; yield 'unreachable'; }
        finally { log.push('finally'); yield 'cleanup pause'; log.push('cleanup end'); }
      }
      var r = returning();
      check(r.next().value === 'pause', 'generator suspends in try');
      var returned = r.return(17);
      check(returned.value === 'cleanup pause' && returned.done === false,
        'return completion pauses at a yield in finally');
      var returnedDone = r.next();
      check(returnedDone.value === 17 && returnedDone.done === true,
        'return completion resumes after yielding finally');
      check(log.join(',') === 'finally,cleanup end', 'finally body runs in order exactly once');
      var afterReturn = r.next();
      check(afterReturn.value === undefined && afterReturn.done === true,
        'generator remains completed after return');

      function* catching() {
        try { yield 'throw pause'; }
        catch (error) { yield 'caught ' + error; }
        finally { yield 'caught cleanup'; }
      }
      var t = catching();
      check(t.next().value === 'throw pause', 'throw generator suspends');
      check(t.throw('injected').value === 'caught injected',
        'throw completion reaches source catch');
      check(t.next().value === 'caught cleanup', 'caught throw still runs finally');
      check(t.next().done === true, 'caught throw completes normally');

      function* rethrowing() {
        try { yield 'throw through finally'; }
        finally { yield 'throw cleanup pause'; }
      }
      var u = rethrowing();
      u.next();
      check(u.throw('original throw').value === 'throw cleanup pause',
        'uncaught throw pauses in finally');
      var propagated = false;
      try { u.next(); } catch (error) { propagated = error === 'original throw'; }
      check(propagated && u.next().done === true,
        'uncaught throw propagates after finally and completes generator');

      console.log('generator return and throw completion ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator return and throw completion ok\n"
    );
}

#[test]
fn generator_return_before_start_skips_body_and_finally() {
    let source = r#"
      var calls = 0;
      function* values() { calls++; try { yield 1; } finally { calls++; } }
      var iterator = values();
      var result = iterator.return('early');
      if (result.value !== 'early' || result.done !== true || calls !== 0) {
        throw new Error('return before start must complete without entering the body');
      }
      console.log('generator early return ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator early return ok\n"
    );
}

#[test]
fn generator_resume_throw_does_not_enter_a_later_try() {
    let source = r#"
      var caught = false;
      function* values() {
        yield 'pause';
        try { yield 'later'; } catch (error) { caught = true; }
      }
      var iterator = values();
      iterator.next();
      var propagated = false;
      try { iterator.throw('injected'); } catch (error) { propagated = error === 'injected'; }
      if (!propagated || caught) throw new Error('throw at yield must not enter a later try');
      console.log('generator later try boundary ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator later try boundary ok\n"
    );
}

#[test]
fn generator_resume_does_not_extend_catch_to_code_after_try() {
    let source = r#"
      function* values() {
        try { yield 'pause'; } catch (error) { }
        throw 'outside';
      }
      var iterator = values();
      iterator.next();
      var observed;
      try { iterator.throw('injected'); } catch (error) { observed = error; }
      if (observed !== 'outside') throw new Error('post-try throw was caught by resumed try');
      console.log('generator handler boundary ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator handler boundary ok\n"
    );
}

#[test]
fn generator_resume_throw_inside_catch_does_not_reenter_that_catch() {
    let source = r#"
      var catches = 0;
      var finallyRuns = 0;
      function* values() {
        try { throw 'initial'; }
        catch (error) { catches++; yield 'pause'; }
        finally { finallyRuns++; }
      }
      var iterator = values();
      iterator.next();
      var propagated = false;
      try { iterator.throw('injected'); } catch (error) { propagated = error === 'injected'; }
      if (!propagated || catches !== 1 || finallyRuns !== 1) {
        throw new Error('throw in catch must bypass its catch arm and run finally');
      }
      console.log('generator catch arm boundary ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator catch arm boundary ok\n"
    );
}

#[test]
fn generator_resume_follows_nested_block_try_and_catch_path() {
    let source = r#"
      var log = [];
      function* values() {
        try {
          { try { yield 'pause'; } catch (error) { log.push('inner ' + error); } }
        } catch (error) {
          log.push('outer ' + error);
        } finally {
          log.push('finally');
        }
      }
      var iterator = values();
      iterator.next();
      var result = iterator.throw('injected');
      if (result.value !== undefined || result.done !== true ||
          log.join(',') !== 'inner injected,finally') {
        throw new Error('resume must follow nested block and inner catch path');
      }
      console.log('generator nested handler path ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator nested handler path ok\n"
    );
}

#[test]
fn generator_resume_inside_nested_catch_runs_outer_finally_once() {
    let source = r#"
      var catches = 0;
      var finalizers = 0;
      function* values() {
        try {
          try { throw 'initial'; }
          catch (error) { catches++; { yield 'pause'; } }
        } finally { finalizers++; }
      }
      var iterator = values();
      iterator.next();
      var propagated = false;
      try { iterator.throw('injected'); }
      catch (error) { propagated = error === 'injected'; }
      if (!propagated || catches !== 1 || finalizers !== 1) {
        throw new Error('nested catch resume must escape through outer finally');
      }
      console.log('generator nested catch finally ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator nested catch finally ok\n"
    );
}
