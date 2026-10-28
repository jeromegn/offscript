use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn iterator_every_matches_direct_iterator_semantics() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error(message); }
      var descriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'every');
      check(typeof Iterator === 'function', 'Iterator global');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'every descriptor');
      check(descriptor.value.name === 'every' && descriptor.value.length === 1, 'every metadata');
      var iteratorPrototypeDescriptor = Object.getOwnPropertyDescriptor(Iterator, 'prototype');
      check(iteratorPrototypeDescriptor.value === Iterator.prototype && !iteratorPrototypeDescriptor.writable && !iteratorPrototypeDescriptor.enumerable && !iteratorPrototypeDescriptor.configurable, 'constructor prototype descriptor');
      check(Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())) === Iterator.prototype, 'array ancestry');
      check(Object.getPrototypeOf(Object.getPrototypeOf('x'[Symbol.iterator]())) === Iterator.prototype, 'string ancestry');
      check(Object.getPrototypeOf(Object.getPrototypeOf(new Uint8Array(0)[Symbol.iterator]())) === Iterator.prototype, 'typed array ancestry');
      check(Object.getPrototypeOf(Object.getPrototypeOf(new Map()[Symbol.iterator]())) === Iterator.prototype, 'map ancestry');
      check(Object.getPrototypeOf(Object.getPrototypeOf(new Set()[Symbol.iterator]())) === Iterator.prototype, 'set ancestry');
      check(Object.getPrototypeOf(Object.getPrototypeOf(Object.getPrototypeOf((function*(){})()))) === Iterator.prototype, 'generator ancestry');
      var constructorDescriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'constructor');
      check(typeof constructorDescriptor.get === 'function' && typeof constructorDescriptor.set === 'function', 'constructor accessor');
      check(constructorDescriptor.get.name === 'get constructor' && constructorDescriptor.get.length === 0, 'constructor getter metadata');
      check(constructorDescriptor.set.name === 'set constructor' && constructorDescriptor.set.length === 1, 'constructor setter metadata');
      check(Iterator.prototype.constructor === Iterator, 'constructor getter');
      check(constructorDescriptor.get.call() === Iterator, 'constructor getter receiver');
      try { constructorDescriptor.set.call(undefined, 1); throw new Error('primitive constructor setter should throw'); }
      catch (e) { check(e instanceof TypeError, 'constructor setter receiver'); }
      try { Iterator.prototype.constructor = 1; throw new Error('home setter should throw'); }
      catch (e) { check(e instanceof TypeError, 'constructor home setter'); }
      check(Iterator.prototype.constructor === Iterator, 'constructor setter');
      var existing = {constructor:'before', [Symbol.toStringTag]:'before'};
      constructorDescriptor.set.call(existing, 'after');
      check(existing.constructor === 'after', 'constructor setter updates own property');
      var tagDescriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, Symbol.toStringTag);
      check(typeof tagDescriptor.get === 'function' && typeof tagDescriptor.set === 'function' && !tagDescriptor.enumerable && tagDescriptor.configurable, 'iterator tag descriptor');
      check(tagDescriptor.get.name === 'get [Symbol.toStringTag]' && tagDescriptor.get.length === 0, 'tag getter metadata');
      check(tagDescriptor.set.name === 'set [Symbol.toStringTag]' && tagDescriptor.set.length === 1, 'tag setter metadata');
      check(Iterator.prototype[Symbol.toStringTag] === 'Iterator', 'iterator tag getter');
      check(tagDescriptor.get.call() === 'Iterator', 'tag getter receiver');
      try { tagDescriptor.set.call(undefined, 'Custom'); throw new Error('primitive tag setter should throw'); }
      catch (e) { check(e instanceof TypeError, 'tag setter receiver'); }
      try { Iterator.prototype[Symbol.toStringTag] = 'Custom'; throw new Error('home tag setter should throw'); }
      catch (e) { check(e instanceof TypeError, 'tag home setter'); }
      tagDescriptor.set.call(existing, 'after');
      check(existing[Symbol.toStringTag] === 'after', 'tag setter updates own property');
      var derivedPrototype = Object.create(Iterator.prototype);
      check(derivedPrototype[Symbol.toStringTag] === 'Iterator', 'inherited iterator tag');
      derivedPrototype[Symbol.toStringTag] = 'Custom';
      check(derivedPrototype[Symbol.toStringTag] === 'Custom', 'inherited tag setter creates own property');
      derivedPrototype = Object.create(Iterator.prototype);
      derivedPrototype.constructor = 1;
      check(derivedPrototype.constructor === 1, 'inherited constructor setter creates own property');
      var globalDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'Iterator');
      check(globalDescriptor.writable && !globalDescriptor.enumerable && globalDescriptor.configurable, 'global descriptor');

      try { Iterator(); throw new Error('call should throw'); } catch (e) { check(e instanceof TypeError, 'call type error'); }
      try { new Iterator(); throw new Error('construct should throw'); } catch (e) { check(e instanceof TypeError, 'construct type error'); }
      function Derived() {}
      Derived.prototype = Object.create(Iterator.prototype);
      var derivedInstance = Reflect.construct(Iterator, [], Derived);
      check(derivedInstance instanceof Derived && derivedInstance instanceof Iterator, 'subclass construction');

      var reads = 0, calls = 0, seen = '';
      var direct = { get next() { reads++; return function() { return calls < 3 ? {value:calls++, done:false} : {done:true}; }; } };
      check(Iterator.prototype.every.call(direct, function(value, index) {
        'use strict';
        check(this === undefined, 'callback this');
        check(index === value, 'callback index');
        seen += value;
        return true;
      }), 'direct result');
      check(reads === 1 && calls === 3 && seen === '012', 'direct iterator consumption');

      var boundReceiver = {}, boundCalls = 0;
      var boundPredicate = function(value, index) {
        check(this === boundReceiver && value === index, 'bound predicate receiver and arguments');
        boundCalls++;
        return true;
      }.bind(boundReceiver);
      var boundIterator = { index:0, next:function(){var index=this.index++;return index < 2 ? {value:index, done:false} : {done:true};} };
      check(Iterator.prototype.every.call(boundIterator, boundPredicate) === true && boundCalls === 2, 'bound callable predicate');
      var classPredicate = class {};
      check(Iterator.prototype.every.call({next:function(){return {done:true};}}, classPredicate) === true, 'class predicate on empty iterator');

      var closeCalls = 0;
      var early = { next:function(){return {value:0, done:false};}, return:function(){closeCalls++; return {};} };
      check(Iterator.prototype.every.call(early, function(){return 0;}) === false && closeCalls === 1, 'early close');
      var closeError = {}, callbackError = {};
      var throwing = { next:function(){return {value:0, done:false};}, return:function(){throw closeError;} };
      try { Iterator.prototype.every.call(throwing, function(){throw callbackError;}); }
      catch (error) { check(error === callbackError, 'callback error precedence'); }
      try { Iterator.prototype.every.call(throwing, function(){return false;}); throw new Error('close should throw'); }
      catch (error) { check(error === closeError, 'normal close error precedence'); }
      var invalidClose = { next:function(){return {value:0, done:false};}, return:1 };
      try { Iterator.prototype.every.call(invalidClose, function(){return false;}); throw new Error('invalid close should throw'); }
      catch (error) { check(error instanceof TypeError, 'invalid return method'); }
      var primitiveClose = { next:function(){return {value:0, done:false};}, return:function(){return 1;} };
      try { Iterator.prototype.every.call(primitiveClose, function(){return false;}); throw new Error('primitive close should throw'); }
      catch (error) { check(error instanceof TypeError, 'primitive return result'); }
      var nextGetterReads = 0, validationCloseCalls = 0;
      var badPredicateClose = { get next(){nextGetterReads++;throw new Error('next must not be read');}, return:function(){validationCloseCalls++;return {};} };
      try { Iterator.prototype.every.call(badPredicateClose, 1); throw new Error('predicate should throw'); }
      catch (error) { check(error instanceof TypeError, 'predicate error precedence'); }
      check(nextGetterReads === 0 && validationCloseCalls === 1, 'predicate validation order and close');
      var noCloseOnStepError = 0;
      var badStep = { next:function(){throw callbackError;}, return:function(){noCloseOnStepError++; return {};} };
      try { Iterator.prototype.every.call(badStep, function(){return true;}); } catch (error) { check(error === callbackError, 'step error'); }
      check(noCloseOnStepError === 0, 'step error must not close');
      print('iterator every ok');
    "#;

    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "iterator every ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}

#[test]
#[ignore = "pending the shared class-constructor call guard in JAWSM class lowering"]
fn iterator_every_base_class_predicate_throws_and_closes() {
    let source = r#"
      var closeCalls = 0;
      var iterator = {
        next:function(){return {value:1, done:false};},
        return:function(){closeCalls++;return {};}
      };
      var predicate = class {};
      try {
        Iterator.prototype.every.call(iterator, predicate);
        throw new Error('class callback should throw');
      } catch (error) {
        if (!(error instanceof TypeError)) throw new Error('expected class-call TypeError');
      }
      if (closeCalls !== 1) throw new Error('class callback failure must close');
      print('base class predicate closes');
    "#;
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "base class predicate closes\n"
    );
}
