use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn async_await_uses_intrinsic_promise_resolve_and_internal_then() {
    let source = r#"
      var IntrinsicPromise = Promise;
      var originalThen = Promise.prototype.then;
      var speciesDescriptor = Object.getOwnPropertyDescriptor(Promise, Symbol.species);
      var marker = {}, thenableCalls = 0;
      async function awaitValue(value) { return await value; }

      Promise = {resolve:function(){ throw marker; }};
      var fromGlobalPoison = awaitValue(11);
      Promise = IntrinsicPromise;

      Promise.prototype.then = function(){ throw marker; };
      var fromThenPoison = awaitValue(12);
      var fromThenable = awaitValue({then:function(resolve, reject){
        thenableCalls++;
        resolve(14);
        reject(15);
      }});
      Promise.prototype.then = originalThen;

      var alreadyFulfilled = IntrinsicPromise.resolve(13);
      Object.defineProperty(Promise, Symbol.species, {configurable:true, get:function(){throw marker;}});
      var fromSpeciesPoison = awaitValue(alreadyFulfilled);
      Object.defineProperty(Promise, Symbol.species, speciesDescriptor);

      var constructorReads = 0, observed = IntrinsicPromise.resolve(16);
      Object.defineProperty(observed, 'constructor', {get:function(){constructorReads++; return IntrinsicPromise;}});
      var fromObserved = awaitValue(observed);
      var throwing = IntrinsicPromise.resolve(17);
      Object.defineProperty(throwing, 'constructor', {get:function(){throw marker;}});
      var fromThrowing = awaitValue(throwing).then(function(){return false;}, function(error){return error === marker;});

      IntrinsicPromise.all([fromGlobalPoison, fromThenPoison, fromThenable, fromSpeciesPoison, fromObserved, fromThrowing]).then(function(values){
        if (values[0] !== 11 || values[1] !== 12 || values[2] !== 14 || values[3] !== 13 || values[4] !== 16 ||
            values[5] !== true || thenableCalls !== 1 || constructorReads !== 1)
          throw new Error('await used a mutable Promise hook or mishandled thenable adoption');
        print('async await intrinsic hooks ok');
      }, function(error){ throw new Error('await unexpectedly rejected: ' + error); });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async await intrinsic hooks ok\n"
    );
}
