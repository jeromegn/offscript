use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn object_assign_copies_snapshot_enumerable_keys_through_set() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Object.assign: ' + label); }
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }

      var method = Object.assign;
      check(typeof method === 'function', 'exists');
      check(method.name === 'assign' && method.length === 2, 'metadata');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'nonconstructible');
      var descriptor = Object.getOwnPropertyDescriptor(Object, 'assign');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'property attributes');
      check(throwsTypeError(function () { new method({}, {}); }), 'constructor rejection');
      check(throwsTypeError(function () { method(); }) && throwsTypeError(function () { method(null); }), 'target conversion');

      var symbol = Symbol('assign-key'), hiddenSymbol = Symbol('hidden-key'), inherited = { inherited: 90 };
      var input = Object.create(inherited);
      input[10] = 'ten'; input[2] = 'two'; input.visible = 3;
      Object.defineProperty(input, 'hidden', { value: 4, enumerable: false, configurable: true });
      input[symbol] = 5;
      Object.defineProperty(input, hiddenSymbol, { value: 6, enumerable: false, configurable: true });
      var target = {}, result = method(target, null, undefined, input);
      check(result === target, 'returns target');
      check(Object.keys(target).join(',') === '2,10,visible', 'own enumerable string keys in order');
      check(target[2] === 'two' && target[10] === 'ten' && target.visible === 3, 'string values copied');
      check(target[symbol] === 5 && Object.getOwnPropertySymbols(target)[0] === symbol, 'enumerable symbol copied');
      check(!Object.prototype.hasOwnProperty.call(target, hiddenSymbol), 'non-enumerable symbol skipped');
      check(!Object.prototype.hasOwnProperty.call(target, 'hidden') && !Object.prototype.hasOwnProperty.call(target, 'inherited'), 'non-enumerable and inherited skipped');

      var calls = 0, setterTarget = {};
      Object.defineProperty(setterTarget, 'x', { configurable: true, set: function (value) { calls++; this.saved = value; } });
      method(setterTarget, { x: 12 });
      check(calls === 1 && setterTarget.saved === 12 && typeof Object.getOwnPropertyDescriptor(setterTarget, 'x').set === 'function', 'own setter is invoked');
      var inheritedSetterCalls = 0, setterPrototype = {};
      Object.defineProperty(setterPrototype, 'y', { set: function (value) { inheritedSetterCalls++; this.yValue = value; } });
      var inheritedSetterTarget = Object.create(setterPrototype);
      method(inheritedSetterTarget, { y: 13 });
      check(inheritedSetterCalls === 1 && inheritedSetterTarget.yValue === 13, 'inherited setter receives target');

      var mutationSource = {}, mutationSymbol = Symbol('removed'), mutationOutput, trace = '';
      Object.defineProperty(mutationSource, 'first', { enumerable: true, configurable: true, get: function () {
        trace += 'a';
        delete mutationSource.second;
        mutationSource.added = 3;
        delete mutationSource[mutationSymbol];
        mutationSource[Symbol('added-symbol')] = 4;
        return 1;
      } });
      Object.defineProperty(mutationSource, 'second', { value: 2, enumerable: true, configurable: true });
      mutationSource[mutationSymbol] = 5;
      mutationOutput = method({}, mutationSource);
      check(trace === 'a' && Object.keys(mutationOutput).join(',') === 'first', 'string own-key snapshot and deletion recheck');
      check(Object.getOwnPropertySymbols(mutationOutput).length === 0, 'symbol snapshot and deletion recheck');

      var changing = {}, changingOutput;
      Object.defineProperty(changing, 'first', { enumerable: true, get: function () {
        Object.defineProperty(changing, 'later', { value: 9, enumerable: false });
        return 1;
      } });
      Object.defineProperty(changing, 'later', { value: 2, enumerable: true, configurable: true });
      changingOutput = method({}, changing);
      check(Object.keys(changingOutput).join(',') === 'first', 'enumerability rechecked after prior getter');

      check(Object.assign({}, 'ab')[0] === 'a' && Object.assign({}, 'ab')[1] === 'b', 'string source boxing');
      check(Object.keys(Object.assign({}, 3)).length === 0, 'number source boxing');
      var marker = {};
      var throwingSource = {};
      Object.defineProperty(throwingSource, 'boom', { enumerable: true, get: function () { throw marker; } });
      var caught = false;
      try { method({}, throwingSource); } catch (error) { caught = error === marker; }
      check(caught, 'getter exception propagates');

      var fixed = {};
      Object.defineProperty(fixed, 'x', { value: 1, writable: false });
      check(throwsTypeError(function () { method(fixed, { x: 2 }); }), 'failed assignment throws');
      check(fixed.x === 1, 'failed assignment preserves target');

      print('Object.assign ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "Object.assign ok\n",
            "optimized={optimized}"
        );
    }
}

#[test]
fn object_assign_skips_snapshotted_symbols_deleted_by_string_getters() {
    let source = r#"
      var key = Symbol('key'), source = {}, target = {};
      Object.defineProperty(source, 'first', { enumerable: true, get: function () {
        delete source[key];
        return 1;
      } });
      source[key] = 2;
      Object.assign(target, source);
      if (target.first !== 1 || Object.getOwnPropertySymbols(target).length !== 0) {
        throw new Error('Object.assign must recheck a snapshotted symbol after string getters');
      }
      print('Object.assign symbol deletion ok');
    "#;
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "Object.assign symbol deletion ok\n"
    );
}
