use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_reduce_methods_cover_order_initial_values_and_live_reads() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.reduce: ' + message); }
      function throwsType(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }

      var source = new Uint8Array([3, 5, 7]);
      var order = '';
      var sum = source.reduce(function(acc, value, index, array) {
        'use strict';
        check(this === undefined && array === source, 'callback receiver and array argument');
        order += index;
        return acc + value;
      }, 1);
      check(sum === 16 && order === '012', 'left-to-right reduction');
      check(source.reduce(function(acc, value) { return acc + value; }) === 15,
        'first element initializes omitted accumulator');
      check(source.reduceRight(function(acc, value, index) { return acc + index + ':' + value + ';'; }, '') ===
        '2:7;1:5;0:3;', 'right-to-left callback order');
      check(source.reduceRight(function(acc, value) { return acc + value; }) === 15,
        'rightmost element initializes omitted accumulator');
      check(source.reduce(function(acc, value) { return String(acc) + value; }, undefined) === 'undefined357',
        'explicit undefined is an initial accumulator');
      check(new BigInt64Array([2n, 4n]).reduce(function(a, b) { return a + b; }) === 6n,
        'BigInt values reach the reducer without Number conversion');

      var retained = [];
      source.reduce(function(acc, value, index) { retained.push(arguments); return acc; }, 0);
      check(retained.length === 3 && retained[0][2] === 0 && retained[1][2] === 1 && retained[2][2] === 2 &&
        retained[0] !== retained[1], 'retained callback arguments remain independent');

      var buffer = new ArrayBuffer(3, {maxByteLength: 3});
      var tracking = new Uint8Array(buffer); tracking.set([1, 2, 3]);
      var observed = [];
      tracking.reduce(function(acc, value, index) {
        observed.push(value === undefined ? 'u' : value);
        if (index === 0) buffer.resize(0);
        return acc;
      }, 0);
      check(observed.join(',') === '1,u,u', 'captured iteration length with live reads after shrink');

      check(throwsType(function(){new Uint8Array(0).reduce(function(a,b){return a+b;});}) &&
        throwsType(function(){new Uint8Array(0).reduceRight(function(a,b){return a+b;});}),
        'empty input without initial value throws');
      check(throwsType(function(){new Uint8Array(0).reduce(null, 0);}), 'noncallable callback throws');
      check(throwsType(function(){Uint8Array.prototype.reduce.call({}, function(a,b){return a+b;}, 0);}) &&
        throwsType(function(){Uint8Array.prototype.reduceRight.call({}, function(a,b){return a+b;}, 0);}),
        'receiver brand checks');
      check(Uint8Array.prototype.reduce.name === 'reduce' && Uint8Array.prototype.reduce.length === 1 &&
        Uint8Array.prototype.reduceRight.name === 'reduceRight' && Uint8Array.prototype.reduceRight.length === 1,
        'builtin metadata');
      print('TypedArray.reduce ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.reduce ok\n"
    );
}
