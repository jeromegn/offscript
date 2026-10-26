use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn all_and_race_use_iterators_constructor_and_captured_resolve() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('promise combinator'); }
      var calls=0, closes=0, marker={}, iterator={
        next:function(){ calls++; return calls <= 2 ? {value:calls,done:false} : {done:true}; },
        return:function(){closes++;return {};}
      };
      var iterable={}; iterable[Symbol.iterator]=function(){return iterator;};
      var original=Promise.resolve, resolveCalls=0;
      Promise.resolve=function(value){resolveCalls++; return original.call(Promise,value);};
      var all=Promise.all(iterable);
      Promise.resolve=original;
      check(calls===3 && resolveCalls===2 && closes===0);
      var race=Promise.race([Promise.resolve(8),Promise.resolve(9)]);
      var finished=0;
      var allChecked=all.then(function(values){check(values.length===2 && values[0]===1 && values[1]===2);finished++;});
      var raceChecked=race.then(function(value){check(value===8);finished++;});
      var closeIterator={next:function(){return {value:1,done:false};},return:function(){closes++;return {};}};
      var closeIterable={}; closeIterable[Symbol.iterator]=function(){return closeIterator;};
      Promise.resolve=function(){throw marker;};
      var failed=Promise.all(closeIterable);
      Promise.resolve=original;
      var failedChecked=failed.then(function(){throw new Error('expected rejection');},function(error){check(error===marker && closes===1);finished++;});
      var invalid=Promise.race(null);
      var invalidChecked=invalid.then(function(){throw new Error('expected rejection');},function(error){check(error instanceof TypeError);finished++;});
      var valueIterator={next:function(){return {done:false,get value(){throw marker;}};},return:function(){closes++;return {};}};
      var valueIterable={}; valueIterable[Symbol.iterator]=function(){return valueIterator;};
      var valueChecked=Promise.race(valueIterable).then(function(){throw new Error('expected rejection');},function(error){check(error===marker && closes===1);finished++;});
      var settled;
      function Custom(executor){executor(function(value){settled=value;},function(error){throw error;});}
      var gets=0;
      Object.defineProperty(Custom,'resolve',{get:function(){gets++;return function(value){return {then:function(ok){ok(value);ok(999);}};};}});
      var custom=Promise.all.call(Custom,[3,4]);
      check(custom instanceof Custom && gets===1 && settled.length===2 && settled[0]===3 && settled[1]===4);
      var raceValue;
      function Deferred(executor){executor(undefined,undefined);executor(function(v){raceValue=v;},function(e){throw e;});}
      Deferred.resolve=function(v){return {then:function(ok){ok(v);}};};
      var deferred=Promise.race.call(Deferred,[21]);
      check(deferred instanceof Deferred && raceValue===21);
      var proto=Object.getPrototypeOf(function(){}), originalCall=proto.call, safe;
      proto.call=function(){throw new Error('modified call');};
      try { safe=Promise.race([55]); } finally { proto.call=originalCall; }
      var safeChecked=safe.then(function(v){check(v===55);finished++;});
      Promise.all([allChecked,raceChecked,failedChecked,invalidChecked,valueChecked,safeChecked]).then(function(){check(finished===6); print('promise combinators ok');});
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "promise combinators ok\n");
}
