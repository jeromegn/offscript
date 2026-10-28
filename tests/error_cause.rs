use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn error_family_installs_cause_from_options_in_spec_order() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Error cause: ' + message); }
      var sentinel = {};
      var inheritedOptions = Object.create({ cause: sentinel });
      var error = new Error('message', inheritedOptions);
      check(error.message === 'message' && error.cause === sentinel, 'inherited cause is installed');
      var descriptor = Object.getOwnPropertyDescriptor(error, 'cause');
      check(descriptor.value === sentinel && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'cause is an own writable configurable non-enumerable data property');

      var reads = 0;
      var explicitUndefined = new TypeError('type', {
        get cause() { reads++; return undefined; }
      });
      check(reads === 1 && Object.prototype.hasOwnProperty.call(explicitUndefined, 'cause') &&
        explicitUndefined.cause === undefined, 'present undefined cause is installed once');

      var evalError = new EvalError('eval', { cause: 19 });
      var uriError = new URIError('uri', { cause: 23 });
      var rangeError = new RangeError('range', { cause: 29 });
      var syntaxError = new SyntaxError('syntax', { cause: 31 });
      var referenceError = new ReferenceError('reference', { cause: 37 });
      check(evalError.cause === 19 && uriError.cause === 23 && rangeError.cause === 29 &&
        syntaxError.cause === 31 && referenceError.cause === 37, 'all native error constructors install cause');

      var absent = new Error('absent', {});
      check(!Object.prototype.hasOwnProperty.call(absent, 'cause'), 'absent cause is not installed');
      var primitiveOptions = [null, undefined, 0, 'cause', Symbol('options'), 1n];
      for (var i = 0; i < primitiveOptions.length; i++) {
        var primitiveError = new TypeError('primitive options', primitiveOptions[i]);
        check(!Object.prototype.hasOwnProperty.call(primitiveError, 'cause'),
          'primitive options are ignored without property lookup');
        var primitiveAggregate = new AggregateError([], undefined, primitiveOptions[i]);
        check(!Object.prototype.hasOwnProperty.call(primitiveAggregate, 'cause'),
          'AggregateError ignores primitive options');
      }

      var trace = '';
      var aggregateOptions = Object.create({ get cause() { trace += 'c'; return undefined; } });
      var aggregateErrors = { [Symbol.iterator]: function () {
        trace += 'i'; return { next: function () { return { done: true }; } };
      } };
      var aggregate = new AggregateError(aggregateErrors, 'aggregate', aggregateOptions);
      check(trace === 'ci' && Object.prototype.hasOwnProperty.call(aggregate, 'cause') &&
        aggregate.cause === undefined, 'AggregateError installs inherited undefined cause before iteration');

      var receiver = {};
      var called = Error.call(receiver, 'called', { cause: sentinel });
      check(called !== receiver && Object.getPrototypeOf(called) === Error.prototype &&
        called.message === 'called' && called.cause === sentinel, 'Error call form returns a fresh Error');
      var calledType = TypeError.call(receiver, 'called type', { cause: sentinel });
      check(calledType !== receiver && Object.getPrototypeOf(calledType) === TypeError.prototype &&
        calledType.name === 'TypeError', 'NativeError call form returns a fresh native error');
      var absentMessage = new Error();
      var undefinedMessage = new Error(undefined);
      check(!Object.prototype.hasOwnProperty.call(absentMessage, 'message') &&
        !Object.prototype.hasOwnProperty.call(undefinedMessage, 'message'), 'absent and undefined messages are omitted');
      var nullMessage = new Error(null);
      check(nullMessage.message === 'null', 'null message is converted to string');
      var messageOrder = '';
      var ordered = new RangeError({ toString: function () { messageOrder += 'm'; return 'ordered'; } }, {
        get cause() { messageOrder += 'c'; return sentinel; }
      });
      check(messageOrder === 'mc' && ordered.message === 'ordered' && ordered.cause === sentinel,
        'message coercion precedes cause lookup');
      class SubError extends SyntaxError {}
      var subclassError = new SubError('subclass', { cause: sentinel });
      check(Object.getPrototypeOf(subclassError) === SubError.prototype && subclassError.cause === sentinel,
        'newTarget prototype is preserved for native error subclasses');

      var constructors = [Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError];
      var prototypes = [Error.prototype, EvalError.prototype, RangeError.prototype, ReferenceError.prototype,
        SyntaxError.prototype, TypeError.prototype, URIError.prototype];
      var names = ['Error', 'EvalError', 'RangeError', 'ReferenceError', 'SyntaxError', 'TypeError', 'URIError'];
      for (var c = 0; c < constructors.length; c++) {
        check(constructors[c].name === names[c] && constructors[c].length === 1,
          'constructor name and length metadata for ' + names[c]);
        var callForm = constructors[c].call(receiver, 'call form');
        var newForm = new constructors[c]('new form');
        check(callForm !== receiver && newForm !== receiver &&
          Object.getPrototypeOf(callForm) === prototypes[c] && Object.getPrototypeOf(newForm) === prototypes[c],
          'call and construct use the right intrinsic prototype for ' + names[c]);
        check(callForm.message === 'call form' && newForm.message === 'new form',
          'call and construct install message for ' + names[c]);
      }

      var marker = {}, abruptOrder = '';
      var messageAbrupt = false;
      try {
        new Error({ toString: function () { abruptOrder += 'm'; throw marker; } },
          { get cause() { abruptOrder += 'c'; return sentinel; } });
      } catch (error) { messageAbrupt = error === marker; }
      check(messageAbrupt && abruptOrder === 'm', 'abrupt message coercion propagates before cause lookup');
      var causeAbrupt = false;
      try { new TypeError('message', { get cause() { abruptOrder += 'c'; throw marker; } }); }
      catch (error) { causeAbrupt = error === marker; }
      check(causeAbrupt && abruptOrder === 'mc', 'abrupt cause getter propagates');

      var iteratorStarted = false, aggregateCauseAbrupt = false;
      var throwingAggregateOptions = { get cause() { throw marker; } };
      var unstartedIterable = { [Symbol.iterator]: function () {
        iteratorStarted = true; return { next: function () { return { done: true }; } };
      } };
      try { new AggregateError(unstartedIterable, undefined, throwingAggregateOptions); }
      catch (error) { aggregateCauseAbrupt = error === marker; }
      check(aggregateCauseAbrupt && !iteratorStarted, 'AggregateError cause error precedes iterator access');
      print('Error cause ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Error cause ok\n"
    );
}
