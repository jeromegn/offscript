use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn disposable_stack_registers_moves_and_disposes_in_reverse_order() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [];
      var stack = new DisposableStack();
      var resource = { [Symbol.dispose]: function () { trace.push(this.tag); }, tag: 'use' };
      var reads = 0;
      var captured = { tag: 'captured', get [Symbol.dispose]() { reads++; return function () { trace.push(this.tag); }; } };
      check(stack.use(null) === null && stack.use(undefined) === undefined, 'nullish use');
      check(stack.use(resource) === resource, 'use returns resource');
      check(stack.use(captured) === captured && reads === 1, 'use gets dispose method once');
      check(stack.adopt('adopted', function (value) { trace.push(value); }) === 'adopted', 'adopt returns value');
      check(stack.defer(function () { trace.push('defer'); }) === undefined, 'defer returns undefined');
      var receivers = [];
      stack.defer(function () { receivers.push(this === globalThis ? 'sloppy-global' : 'sloppy-other'); });
      stack.defer(function () { 'use strict'; receivers.push(this === undefined ? 'strict-undefined' : 'strict-other'); });
      var boundReceiver = {};
      stack.defer(function () { receivers.push(this === boundReceiver ? 'bound' : 'bound-other'); }.bind(boundReceiver));
      stack.adopt('adopt-receiver', function (value) { 'use strict'; receivers.push(this === undefined ? value : 'adopt-other'); });
      var moved = stack.move();
      check(stack.disposed && !moved.disposed, 'move transfers pending state');
      moved[Symbol.dispose]();
      check(trace.join(',') === 'defer,adopted,captured,use', 'reverse disposal order and receiver');
      check(reads === 1, 'saved dispose method is called without rereading property');
      check(receivers.join(',') === 'adopt-receiver,bound,strict-undefined,sloppy-global', 'undefined callback receivers');
      check(moved.disposed && moved.dispose() === undefined && moved.dispose() === undefined, 'dispose is idempotent');
      check(DisposableStack.prototype[Symbol.dispose] === DisposableStack.prototype.dispose, 'dispose symbol alias');
      check(Object.prototype.toString.call(new DisposableStack()) === '[object DisposableStack]', 'toStringTag');
      print('disposable stack ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "disposable stack ok\n"
    );
}

#[test]
fn disposable_stack_suppresses_multiple_errors_and_reentry_sees_disposed_state() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var stack = new DisposableStack();
      var first = new Error('first'), second = new Error('second'), calls = 0;
      stack.defer(function () {
        calls++;
        check(stack.disposed, 'state set before callbacks');
        check(stack.dispose() === undefined, 'reentrant disposal is inert');
        throw first;
      });
      stack.defer(function () { calls++; throw second; });
      var thrown;
      try { stack.dispose(); } catch (error) { thrown = error; }
      check(calls === 2, 'each disposer runs exactly once');
      check(thrown instanceof SuppressedError && thrown.error === first &&
        thrown.suppressed === second, 'later disposal error suppresses prior error');
      check(stack.disposed, 'stack remains disposed after errors');
      var classStack = new DisposableStack();
      classStack.defer(class {});
      var classCallThrew = false;
      try { classStack.dispose(); } catch (error) { classCallThrew = error instanceof TypeError; }
      check(classCallThrew, 'class callbacks are callable but throw when invoked');
      print('disposable stack errors ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "disposable stack errors ok\n"
    );
}

#[test]
fn disposable_stack_checks_registration_branding_and_constructor_prototypes() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var stack = new DisposableStack();
      var getterError = { marker: 'getter' }, getterReads = 0;
      var throwing = { get [Symbol.dispose]() { getterReads++; throw getterError; } };
      var threwGetter;
      try { stack.use(throwing); } catch (error) { threwGetter = error; }
      check(threwGetter === getterError && getterReads === 1, 'throwing dispose getter propagates once');
      var noncallable = { [Symbol.dispose]: 1 }, typeError = false;
      try { stack.use(noncallable); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'noncallable dispose method rejected');

      var badUse = false, badDispose = false, badMove = false, badDisposed = false;
      try { DisposableStack.prototype.use.call({}, null); } catch (error) { badUse = error instanceof TypeError; }
      try { DisposableStack.prototype.dispose.call({}); } catch (error) { badDispose = error instanceof TypeError; }
      try { DisposableStack.prototype.move.call({}); } catch (error) { badMove = error instanceof TypeError; }
      try { Object.getOwnPropertyDescriptor(DisposableStack.prototype, 'disposed').get.call({}); }
      catch (error) { badDisposed = error instanceof TypeError; }
      check(badUse && badDispose && badMove && badDisposed, 'borrowed methods enforce internal slot');

      class DerivedStack extends DisposableStack {}
      var derived = new DerivedStack();
      check(Object.getPrototypeOf(derived) === DerivedStack.prototype, 'constructor honors newTarget prototype');
      function PrimitivePrototypeTarget() {}
      PrimitivePrototypeTarget.prototype = 1;
      var fallback = Reflect.construct(DisposableStack, [], PrimitivePrototypeTarget);
      check(Object.getPrototypeOf(fallback) === DisposableStack.prototype, 'constructor falls back for primitive newTarget prototype');
      var BoundStack = DisposableStack.bind(null);
      var boundInstance = new BoundStack();
      check(Object.getPrototypeOf(boundInstance) === DisposableStack.prototype, 'bound constructor preserves intrinsic prototype');
      var moved = derived.move();
      check(Object.getPrototypeOf(moved) === DisposableStack.prototype, 'move creates base DisposableStack');
      check(derived.disposed && !moved.disposed, 'move from subclass transfers state');
      print('disposable stack brands ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "disposable stack brands ok\n"
    );
}

#[test]
fn disposable_stack_nests_three_disposal_errors_in_execution_order() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var stack = new DisposableStack();
      var first = { id: 1 }, second = { id: 2 }, third = { id: 3 };
      stack.defer(function () { throw first; });
      stack.defer(function () { throw second; });
      stack.defer(function () { throw third; });
      var thrown;
      try { stack.dispose(); } catch (error) { thrown = error; }
      check(thrown instanceof SuppressedError && thrown.error === first, 'outer error is last disposer');
      check(thrown.suppressed instanceof SuppressedError &&
        thrown.suppressed.error === second && thrown.suppressed.suppressed === third,
        'nested suppressed errors follow disposal order');
      print('disposable stack suppression order ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "disposable stack suppression order ok\n"
    );
}
