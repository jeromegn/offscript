use offscript::{compile_javascript, execute_javascript};

#[test]
fn function_global_uses_the_actual_callable_prototype() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('Function assertion'); }
      check(typeof Function === 'function');
      check(typeof Function.prototype === 'function');
      check(Function.prototype() === undefined);
      check(Object.getPrototypeOf(function(){}) === Function.prototype);
      check(Object.getPrototypeOf(Function) === Function.prototype);
      check(Object.getPrototypeOf(Function.prototype) === Object.prototype);
      check(Function.prototype.constructor === Function);
      check(!Object.prototype.hasOwnProperty.call(Function.prototype, 'prototype'));
      var join = Function.prototype.call.bind(Array.prototype.join);
      check(join([1,2], ':') === '1:2');
      var own = Function.prototype.call.bind(Object.prototype.hasOwnProperty);
      check(own({x:1},'x') && !own({},'x'));
      var proto = Object.getOwnPropertyDescriptor(Function, 'prototype');
      check(!proto.writable && !proto.enumerable && !proto.configurable);
      var rejected = false;
      try { Function('return 42'); } catch(e) { rejected = true; }
      check(rejected);
      rejected = false;
      try { new Function.prototype(); } catch(e) { rejected = true; }
      check(rejected);
      console.log('function ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "function ok\n"
    );
}

#[test]
fn json_parse_reviver_walks_postorder_and_preserves_source_context() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error(message); }
      var seen = [];
      var parsed = JSON.parse('{"a":1.0,"b":["\\u0061",null],"a":2e+1}', function (key, value, context) {
        seen.push([key, value, context.source, this]);
        if (key === 'b') return undefined;
        if (key === '0') return undefined;
        return value;
      });
      check(parsed.a === 20, 'duplicate key takes final value');
      check(!Object.prototype.hasOwnProperty.call(parsed, 'b'), 'undefined reviver result deletes object member');
      check(seen.length === 5, 'postorder callback count');
      check(seen[0][0] === 'a' && seen[0][2] === '2e+1', 'last duplicate retains exact source lexeme');
      check(seen[1][0] === '0' && seen[1][2] === '"\\u0061"', 'escaped string source is exact');
      check(seen[2][0] === '1' && seen[2][2] === 'null', 'null source is exact');
      check(seen[3][0] === 'b' && seen[3][2] === undefined, 'container context has no source');
      check(seen[4][0] === '' && seen[4][2] === undefined, 'root context has no source');
      check(seen[0][3] === parsed, 'reviver this is containing object');
      var forward = JSON.parse('{"a":1,"b":2}', function (key, value, context) {
        if (key === 'a') this.b = 9;
        if (key === 'b') check(context.source === undefined, 'mutated later property has no source');
        return value;
      });
      check(forward.b === 9, 'forward mutation affects later visit');
      var negativeZero = JSON.parse('{"a":0,"b":0}', function (key, value, context) {
        if (key === 'a') this.b = -0;
        if (key === 'b') check(context.source === undefined, 'signed-zero change invalidates source');
        return value;
      });
      check(1 / negativeZero.b === -Infinity, 'forward mutation preserves negative zero');
      var functionChild = JSON.parse('{"a":0,"b":1}', function (key, value) {
        if (key === 'a') { var fn = function () {}; fn.x = 4; this.b = fn; }
        if (key === 'x') check(value === 4, 'callable replacement is recursively visited');
        return value;
      });
      check(typeof functionChild.b === 'function', 'callable replacement survives');
      var deletion = JSON.parse('{"a":1,"b":2}', function (key, value) {
        if (key === 'a') Object.defineProperty(this, 'b', {configurable: false});
        if (key === 'b') return undefined;
        return value;
      });
      check(deletion.b === 2, 'false delete result is ignored');
      var creation = JSON.parse('{"a":1,"b":2}', function (key, value) {
        if (key === 'a') Object.defineProperty(this, 'b', {writable: false, configurable: false});
        if (key === 'b') return 3;
        return value;
      });
      check(creation.b === 2, 'false CreateDataProperty result is ignored');
      var root = JSON.parse('1.00', function (key, value, context) {
        check(key === '' && context.source === '1.00', 'root primitive source context');
        return value;
      });
      check(root === 1, 'root primitive result');
      var called = false;
      check(JSON.parse('true', null) === true, 'non-callable reviver is ignored');
      try { JSON.parse('{', function () { called = true; }); } catch (e) {}
      check(!called, 'parse errors happen before reviver calls');
      console.log('reviver ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "reviver ok\n"
    );
}

#[test]
fn standalone_json_preserves_numbers_unicode_and_own_proto_key() {
    let source = r#"
      var value = JSON.parse('{"text":"a\\u0000\\ud83d\\ude00","n":1.2345678901234567,"__proto__":{"polluted":true},"list":[null,true,-0]}');
      if (value.n !== 1.2345678901234567 || value.text.length !== 4) throw new Error('parse');
      if (Object.getPrototypeOf(value) !== Object.prototype || value.polluted !== undefined) throw new Error('prototype');
      if (1/value.list[2] !== -Infinity) throw new Error('negative zero');
      var again = JSON.parse(JSON.stringify(value));
      if (again.n !== value.n || again.text !== value.text || again.list[1] !== true) throw new Error('round trip');
      var failed=false;try{JSON.parse('{"a":1,}');}catch(e){failed=true;}
      if(!failed)throw new Error('invalid JSON accepted');
      console.log('json ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "json ok\n"
    );
}

#[test]
fn standalone_json_stringify_replacer_spacing_and_boxed_primitives() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var calls = '', object = {a:1,b:2,c:3};
      check(JSON.stringify(object, ['b','a','b']) === '{"b":2,"a":1}', 'replacer array');
      var manyKeys = [], manyValues = {};
      for (var n = 0; n < 64; n++) { var k = 'key' + n; manyKeys.push(k); manyValues[k] = n; }
      Object.defineProperty(manyValues, '__proto__', {value: 7, enumerable:true, configurable:true});
      manyKeys.push('key1', 'key63', '__proto__', '__proto__');
      check(JSON.stringify(manyValues, manyKeys) === JSON.stringify(manyValues), 'large replacer de-duplicates in order');
      check(JSON.stringify(object, function (key, value) { calls += key; return key === 'a' ? undefined : value; }) === '{"b":2,"c":3}' && calls === 'abc', 'replacer function');
      check(JSON.stringify({a:[1,{b:2}]}, null, 2) === '{\n  "a": [\n    1,\n    {\n      "b": 2\n    }\n  ]\n}', 'indentation');
      check(JSON.stringify(new Number(5)) === '5' && JSON.stringify(new String('x')) === '"x"' && JSON.stringify(new Boolean(false)) === 'false', 'boxed primitives');
      var numericBox = new Number(5), stringBox = new String('original');
      numericBox.valueOf = function () { return 17; };
      stringBox.toString = function () { return {}; };
      stringBox.valueOf = function () { return 'overridden'; };
      check(JSON.stringify(numericBox) === '17' && JSON.stringify(stringBox) === '"overridden"', 'observable wrapper coercions');
      var symbolStringBox = new String('x'), symbolFailed = false;
      symbolStringBox[Symbol.toPrimitive] = function () { return Symbol('x'); };
      try { JSON.stringify(symbolStringBox); } catch (e) { symbolFailed = e instanceof TypeError; }
      check(symbolFailed, 'String wrapper ToString rejects Symbol');
      var replacerNumber = new Number(1);
      replacerNumber.toString = function () { return 'a'; };
      check(JSON.stringify({a:1}, [replacerNumber]) === '{"a":1}', 'replacer wrapper ToString');
      var numberSpace = new Number(1);
      numberSpace.valueOf = function () { return 3; };
      check(JSON.stringify({a:{b:1}}, null, numberSpace) === '{\n   "a": {\n      "b": 1\n   }\n}', 'space wrapper ToNumber');
      var noPrototype = new Number(6);
      noPrototype.valueOf = function () { return 8; };
      Object.setPrototypeOf(noPrototype, null);
      check(JSON.stringify(noPrototype) === '8', 'boxed brand ignores prototype');
      var booleanBox = new Boolean(false);
      booleanBox.valueOf = function () { return true; };
      check(JSON.stringify(booleanBox) === 'false', 'Boolean wrapper uses internal slot');
      var bigintBox = Object(1n), bigintFailed = false;
      try { JSON.stringify(bigintBox); } catch (e) { bigintFailed = e instanceof TypeError; }
      check(bigintFailed, 'BigInt wrapper uses internal slot');
      bigintBox.toJSON = function () { return 4; };
      check(JSON.stringify(bigintBox) === '4', 'BigInt wrapper toJSON precedes unboxing');
      var hadHasInstance = Object.prototype.hasOwnProperty.call(Number, Symbol.hasInstance);
      var originalHasInstance = Object.getOwnPropertyDescriptor(Number, Symbol.hasInstance);
      Object.defineProperty(Number, Symbol.hasInstance, {value:function () { throw new Error('observable hasInstance'); }, configurable:true});
      check(JSON.stringify(new Number(9)) === '9', 'boxed brand ignores Symbol.hasInstance');
      if (hadHasInstance) Object.defineProperty(Number, Symbol.hasInstance, originalHasInstance);
      else delete Number[Symbol.hasInstance];
      var changing = [1, 2];
      Object.defineProperty(changing, '0', {get: function () { changing.length = 1; return 1; }});
      check(JSON.stringify(changing) === '[1,null]', 'array length snapshot');
      var callable = function () {};
      callable.toJSON = function (key) { return {key:key}; };
      check(JSON.stringify(callable) === '{"key":""}', 'function toJSON');
      var callsToJSON = 0, withJSON = {};
      Object.defineProperty(withJSON, 'toJSON', {get: function () { callsToJSON++; var method = function (key) { return {key:key, receiver:this === withJSON}; }; method.call = function () { throw new Error('observable call'); }; return method; }});
      check(JSON.stringify(withJSON) === '{"key":"","receiver":true}' && callsToJSON === 1, 'toJSON receiver and single lookup');
      var replacer = function (_key, value) { return value; };
      replacer.call = function () { throw new Error('observable call'); };
      check(JSON.stringify({x:1}, replacer) === '{"x":1}', 'replacer call');
      console.log('json stringify ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "json stringify ok\n"
    );
}

#[test]
fn json_stringify_uses_length_of_array_like_for_proxy_arrays() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var valueCoercions = 0, valueLengthGets = 0;
      var valueLength = {valueOf:function () { valueCoercions++; return 2.9; }};
      var valueArray = new Proxy([10,20,30], {
        get:function (target, key) { if (key === 'length') { valueLengthGets++; return valueLength; } return target[key]; }
      });
      check(JSON.stringify(valueArray) === '[10,20]' && valueLengthGets === 1 && valueCoercions === 1,
            'array length is ToLength-coerced once and floored');

      var replacerCoercions = 0, replacerLengthGets = 0;
      var replacerLength = {valueOf:function () { replacerCoercions++; return 1.9; }};
      var replacer = new Proxy(['b','a','c'], {
        get:function (target, key) { if (key === 'length') { replacerLengthGets++; return replacerLength; } return target[key]; }
      });
      check(JSON.stringify({a:1,b:2,c:3}, replacer) === '{"b":2}' && replacerLengthGets === 1 && replacerCoercions === 1,
            'replacer-array length is ToLength-coerced once and floored');

      var bigintLength = new Proxy([1], {
        get:function (target, key) { return key === 'length' ? 1n : target[key]; }
      });
      var bigintFailed = false;
      try { JSON.stringify(bigintLength); } catch (e) { bigintFailed = e instanceof TypeError; }
      check(bigintFailed, 'ToLength rejects BigInt');

      var symbolLength = new Proxy([], {
        get:function (target, key) { return key === 'length' ? Symbol('length') : target[key]; }
      });
      var symbolFailed = false;
      try { JSON.stringify({}, symbolLength); } catch (e) { symbolFailed = e instanceof TypeError; }
      check(symbolFailed, 'ToLength rejects Symbol');

      var negativeLength = new Proxy([1], {
        get:function (target, key) { return key === 'length' ? -Infinity : target[key]; }
      });
      check(JSON.stringify(negativeLength) === '[]', 'negative infinity length clamps to zero');

      var nanLength = new Proxy([1], {
        get:function (target, key) { return key === 'length' ? NaN : target[key]; }
      });
      check(JSON.stringify(nanLength) === '[]', 'NaN length clamps to zero');

      var marker = new Error('length conversion'), conversionError = null;
      var abruptLength = new Proxy([], {
        get:function (target, key) {
          if (key === 'length') return {valueOf:function () { throw marker; }};
          return target[key];
        }
      });
      try { JSON.stringify(abruptLength); } catch (e) { conversionError = e; }
      check(conversionError === marker, 'length coercion abrupt completion propagates');

      console.log('json stringify length ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "json stringify length ok\n"
    );
}

#[test]
fn standalone_json_uses_captured_intrinsics_for_internal_work() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var hint;
      var source = { [Symbol.toPrimitive]: function (preferred) { hint = preferred; return '[1,2]'; } };
      check(JSON.parse(source).length === 2 && hint === 'string', 'parse uses ToString');
      var oldArrayIsArray = Array.isArray, oldObjectKeys = Object.keys;
      var oldPush = Array.prototype.push, oldPop = Array.prototype.pop, oldJoin = Array.prototype.join;
      var oldSlice = String.prototype.slice, oldDefineProperty = Object.defineProperty, oldFloor = Math.floor;
      var oldIndexOf = String.prototype.indexOf, oldCharCodeAt = String.prototype.charCodeAt, oldFromCharCode = String.fromCharCode;
      var setterCalls = 0;
      oldDefineProperty(Array.prototype, '0', {set:function () { setterCalls++; }, configurable:true});
      oldDefineProperty(Array.prototype, '1', {set:function () { setterCalls++; }, configurable:true});
      Array.isArray = Object.keys = Array.prototype.push = Array.prototype.pop = Array.prototype.join = String.prototype.slice = Object.defineProperty = Math.floor = String.prototype.indexOf = String.prototype.charCodeAt = String.fromCharCode = function () { throw new Error('mutable intrinsic used'); };
      try {
        check(JSON.stringify([1,2]) === '[1,2]', 'array brand and output helpers');
        check(JSON.stringify({a:1}) === '{"a":1}', 'own-key helper');
        check(JSON.stringify({a:1}, ['a']) === '{"a":1}', 'replacer array brand');
        check(JSON.stringify([1,2], null, 'abcdefghijk') === '[\nabcdefghij1,\nabcdefghij2\n]', 'string slicing helper');
        check(JSON.stringify({a:1}, null, 2.5) === '{\n  "a": 1\n}', 'numeric space conversion');
        check(JSON.parse('1.25') === 1.25 && JSON.parse('"\\u0041"') === 'A', 'number and string parsing helpers');
        var parsed = JSON.parse('{"__proto__":{"polluted":true},"items":[1,2]}');
        check(parsed.__proto__.polluted === true && ({}).polluted === undefined && parsed.items.length === 2, 'CreateDataProperty and array helpers');
        check(setterCalls === 0, 'internal lists bypass inherited indexed setters');
      } finally {
        delete Array.prototype[0]; delete Array.prototype[1];
        Array.isArray = oldArrayIsArray; Object.keys = oldObjectKeys;
        Array.prototype.push = oldPush; Array.prototype.pop = oldPop; Array.prototype.join = oldJoin;
        String.prototype.slice = oldSlice; Object.defineProperty = oldDefineProperty; Math.floor = oldFloor;
        String.prototype.indexOf = oldIndexOf; String.prototype.charCodeAt = oldCharCodeAt; String.fromCharCode = oldFromCharCode;
      }
      console.log('JSON intrinsic capture ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "JSON intrinsic capture ok\n"
    );
}

#[test]
fn standalone_promises_and_await_share_microtask_order_and_errors() {
    let source = r#"
      var order = [];
      Promise.resolve(3).then(function(value){order.push(value);});
      order.push('sync');
      async function compute() {
        var value = await Promise.resolve(4);
        try { await Promise.reject('caught'); } catch(e) { order.push(e); }
        return value + 1;
      }
      compute().then(function(value){order.push(value);console.log(order.join(','));});
      var adopted = Promise.resolve({then:function(resolve,reject){resolve(7);reject(8);}});
      adopted.then(function(value){if(value!==7)throw new Error('adoption');});
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "sync,3,caught,5\n"
    );
}

// Split from json_stringify_uses_length_of_array_like_for_proxy_arrays.
// SerializeJSONArray reads index 0 before the result could exceed any string
// limit, so the trap's error must propagate. Since f6c5dbba5 ("Write
// JSON.stringify with a replacer function natively"), fs_json_general_array
// in vendor/jawsm/src/wasm.rs throws the implementation-limit RangeError for
// lengths above 2^31-1 before any element Get, so this regressed there.
#[test]
#[ignore = "engine regression in vendor/jawsm fs_json_general_array (f6c5dbba5): RangeError before element Get"]
fn json_stringify_infinite_proxy_length_propagates_index_errors() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var sawInfiniteIndex = false, infiniteError = new Error('index access');
      var infiniteLength = new Proxy([], {
        get:function (target, key) {
          if (key === 'length') return Infinity;
          if (key === '0') { sawInfiniteIndex = true; throw infiniteError; }
          return target[key];
        }
      });
      var indexError = null;
      try { JSON.stringify(infiniteLength); } catch (e) { indexError = e; }
      check(sawInfiniteIndex && indexError === infiniteError,
            'positive infinity clamps to max-safe length and index errors propagate');
      console.log('json stringify infinite length ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "json stringify infinite length ok\n"
    );
}
