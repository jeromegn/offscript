use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn computed_super_references_cache_the_key_and_preserve_the_receiver() {
    let source = r#"
      function check(ok, label) { if (!ok) throw new Error(label); }
      var keyCalls = 0, primitiveCalls = 0, gets = 0, sets = 0;
      var literalProto = { answer: 41 };
      var protoLiteral = { __proto__: literalProto, read() { return super.answer; } };
      var stringProtoLiteral = { '__proto__': literalProto, read() { return super.answer; } };
      var nullProtoLiteral = { __proto__: null };
      var primitiveProtoLiteral = { __proto__: 1 };
      var computedProtoLiteral = { ['__proto__']: literalProto };
      var methodProtoLiteral = { __proto__() { return 1; } };
      var __proto__ = literalProto;
      var shorthandProto = { __proto__ };
      check(Object.getPrototypeOf(protoLiteral) === literalProto && protoLiteral.read() === 41,
        'object literal prototype setter initializes super home-object base');
      check(Object.getPrototypeOf(stringProtoLiteral) === literalProto && stringProtoLiteral.read() === 41,
        'string-named object literal prototype setter');
      check(Object.getPrototypeOf(nullProtoLiteral) === null && !Object.prototype.hasOwnProperty.call(nullProtoLiteral, '__proto__'),
        'null prototype setter creates no own property');
      check(Object.getPrototypeOf(primitiveProtoLiteral) === Object.prototype
        && !Object.prototype.hasOwnProperty.call(primitiveProtoLiteral, '__proto__'),
        'primitive prototype setter value is ignored');
      check(Object.getPrototypeOf(computedProtoLiteral) === Object.prototype
        && computedProtoLiteral.__proto__ === literalProto,
        'computed __proto__ remains ordinary property');
      check(Object.getPrototypeOf(methodProtoLiteral) === Object.prototype
        && typeof methodProtoLiteral.__proto__ === 'function',
        'method named __proto__ remains ordinary method');
      check(Object.getPrototypeOf(shorthandProto) === Object.prototype
        && shorthandProto.__proto__ === literalProto,
        'shorthand __proto__ remains ordinary property');
      var arraySuperHome = { read() { return super[0]; } };
      Object.setPrototypeOf(arraySuperHome, [42]);
      check(arraySuperHome.read() === 42, 'super reads dense array prototype indices');
      var typedArraySuperHome = { read() { return super[0]; } };
      Object.setPrototypeOf(typedArraySuperHome, new Uint8Array([43]));
      check(typedArraySuperHome.read() === 43, 'super reads typed-array prototype indices');
      var sloppyObjectMethods = {
        method() { return typeof this; },
        get value() { return typeof this; }
      };
      check(sloppyObjectMethods.method.call(3) === 'object', 'sloppy object method boxes primitive receiver');
      check(Object.getOwnPropertyDescriptor(sloppyObjectMethods, 'value').get.call(3) === 'object',
        'sloppy object accessor boxes primitive receiver');
      var key = { [Symbol.toPrimitive]: function(hint) {
        primitiveCalls++; check(hint === 'string', 'property key hint'); return 'value';
      }};
      class Base {
        get value() { gets++; return this._value; }
        set value(v) { sets++; this._value = v; }
      }
      class Derived extends Base {
        read(k) { return super[k]; }
        readConst() { return super.value; }
        writeConst(v) { return super.value = v; }
        write(k, rhs) { return super[k] = rhs(); }
        add(k, rhs) { return super[k] += rhs(); }
        and(k, rhs) { return super[k] &&= rhs(); }
        post(k) { return super[k]++; }
        bump(k) { return super[k] += 1; }
      }
      var d = new Derived(); d._value = 4;
      function countedKey() { keyCalls++; return key; }
      check(d.read(countedKey()) === 4 && keyCalls === 1 && primitiveCalls === 1, 'computed get');
      check(d.write(countedKey(), function(){ return 7; }) === 7, 'simple assignment result');
      check(d._value === 7 && keyCalls === 2 && primitiveCalls === 2 && sets === 1, 'simple assignment receiver');
      check(d.add(countedKey(), function(){ return 2; }) === 9, 'compound assignment result');
      check(d._value === 9 && keyCalls === 3 && primitiveCalls === 3 && gets === 2 && sets === 2, 'compound assignment ordering');
      check(d.and(countedKey(), function(){ return 11; }) === 11, 'logical assignment result');
      check(d._value === 11 && keyCalls === 4 && primitiveCalls === 4 && gets === 3 && sets === 3, 'logical assignment');
      check(d.post(countedKey()) === 11 && d._value === 12, 'postfix update');
      check(keyCalls === 5 && primitiveCalls === 5 && gets === 4 && sets === 4, 'update reference');
      var overridden = new Derived(); overridden._value = 13;
      overridden.constructor = function WrongConstructor() {};
      check(overridden.read('value') === 13 && overridden.readConst() === 13, 'super uses method home object, not receiver constructor');
      check(overridden.writeConst(14) === 14 && overridden._value === 14, 'constant super assignment uses home object');
      var receiverSetterCalls = 0;
      var borrowed = Object.create({ set value(v) { receiverSetterCalls++; } });
      check(Derived.prototype.write.call(borrowed, 'value', function(){ return 31; }) === 31
        && borrowed._value === 31 && receiverSetterCalls === 0,
        'super setter lookup uses home object and passes borrowed receiver');
      check(Derived.prototype.writeConst.call(borrowed, 32) === 32 && borrowed._value === 32,
        'constant super setter uses home object and borrowed receiver');
      var selectedSetter = '';
      var oldSetter = { set slot(v) { selectedSetter = 'old'; } };
      var newSetter = { set slot(v) { selectedSetter = 'new'; } };
      class SetterBase extends Base { write(rhs) { return super.slot = rhs(); } }
      Object.setPrototypeOf(SetterBase.prototype, oldSetter);
      var setterInstance = new SetterBase();
      check(setterInstance.write(function() {
        Object.setPrototypeOf(SetterBase.prototype, newSetter);
        return 5;
      }) === 5 && selectedSetter === 'old', 'super assignment retains captured base across RHS');
      var oldBase = { slot: 1 }, newBase = { slot: 2 };
      class DynamicBase extends Base { read(k) { return super[k()]; } }
      Object.setPrototypeOf(DynamicBase.prototype, oldBase);
      var dynamic = new DynamicBase();
      check(dynamic.read(function() {
        Object.setPrototypeOf(DynamicBase.prototype, newBase);
        return 'slot';
      }) === 2, 'super base is observed after computed key evaluation');
      var readOld = { p: 'ok' }, readNew = { p: 'bad' };
      var readHome = { read() { return super[readKey]; } };
      Object.setPrototypeOf(readHome, readOld);
      var readKey = { toString() { Object.setPrototypeOf(readHome, readNew); return 'p'; } };
      check(readHome.read() === 'ok', 'GetSuperBase precedes ToPropertyKey in GetValue');
      var putResult = '', putOld = { set p(v) { putResult = 'ok'; } }, putNew = { set p(v) { putResult = 'bad'; } };
      var putHome = { write() { super[putKey] = 10; } };
      Object.setPrototypeOf(putHome, putOld);
      var putKey = { toString() { Object.setPrototypeOf(putHome, putNew); return 'p'; } };
      putHome.write();
      check(putResult === 'ok', 'GetSuperBase precedes ToPropertyKey in PutValue');
      var updateOld = { p: 1 }, updateNew = { p: -1 };
      var updateHome = { increment() { return ++super[updateKey]; } };
      Object.setPrototypeOf(updateHome, updateOld);
      var updateKey = { toString() { Object.setPrototypeOf(updateHome, updateNew); return 'p'; } };
      check(updateHome.increment() === 2 && updateHome.p === 2 && updateOld.p === 1 && updateNew.p === -1,
        'GetSuperBase precedes ToPropertyKey in update');
      var compoundOld = { p: 1 }, compoundNew = { p: -1 };
      var compoundHome = { increment() { return super[compoundKey] += 1; } };
      Object.setPrototypeOf(compoundHome, compoundOld);
      var compoundKey = { toString() { Object.setPrototypeOf(compoundHome, compoundNew); return 'p'; } };
      check(compoundHome.increment() === 2 && compoundHome.p === 2 && compoundOld.p === 1 && compoundNew.p === -1,
        'GetSuperBase precedes ToPropertyKey in compound assignment');
      var keyTiming = [];
      var timingKey = { toString() { keyTiming.push('key'); return 'slot'; } };
      var timingBase = {
        get slot() { keyTiming.push('get'); return 1; },
        set slot(v) { keyTiming.push('set'); }
      };
      var timingHome = {
        write(rhs) { return super[timingKey] = rhs(); },
        add(rhs) { return super[timingKey] += rhs(); }
      };
      Object.setPrototypeOf(timingHome, timingBase);
      timingHome.write(function(){ keyTiming.push('rhs'); return 2; });
      check(keyTiming.join(',') === 'rhs,key,set', 'PutValue converts key after RHS');
      keyTiming.length = 0;
      timingHome.add(function(){ keyTiming.push('rhs'); return 2; });
      check(keyTiming.join(',') === 'key,get,rhs,set', 'GetValue converts key before compound RHS');
      var symbol = Symbol('slot');
      Base.prototype[symbol] = 20;
      check(d.bump(symbol) === 21 && d[symbol] === 21, 'symbol super write receiver');
      class ReceiverBase {
        get kind() { return typeof this; }
        static get mark() { return this.tag; }
        static value = 23;
      }
      class ReceiverDerived extends ReceiverBase {
        kindValue = super.kind;
        static copied = super.value;
        static { this.blockValue = super.value; }
        read(k) { return super[k]; }
        readConst() { return super.kind; }
        arrow(k) { return (() => super[k])(); }
        afterPlainCall(k) { (function ordinaryCall() { return 1; })(); return super[k]; }
        afterNestedThrow(fn) { try { fn(); } catch(e) {} return super.kind; }
        async readAfterAwait(k) { await 0; return super[k]; }
        static readMark() { return super.mark; }
      }
      check(ReceiverDerived.prototype.read.call(3, 'kind') === 'number', 'borrowed primitive keeps home object and receiver');
      check(ReceiverDerived.prototype.readConst.call(3) === 'number', 'constant super read uses home object');
      check(new ReceiverDerived().kindValue === 'object', 'instance field initializer uses constructor home object');
      check(ReceiverDerived.prototype.arrow.call({constructor: function Wrong(){ }}, 'kind') === 'object', 'arrow retains lexical home object');
      check(ReceiverDerived.prototype.afterPlainCall.call(3, 'kind') === 'number',
        'ordinary nested call leaves enclosing method home object intact');
      check(ReceiverDerived.prototype.afterNestedThrow.call({}, function(){ throw new Error('nested'); }) === 'object',
        'home object restores after nested exception');
      ReceiverDerived.prototype.readAfterAwait.call(3, 'kind').then(function(value) {
        check(value === 'number', 'async continuation retains home object and primitive receiver');
        print('async super home object ok');
      }, function(error) {
        print('async super rejected: ' + error);
      });
      var asyncObjectBase = { get kind() { return typeof this; } };
      var asyncObjectHome = {
        async read(k) { await 0; return super[k]; }
      };
      Object.setPrototypeOf(asyncObjectHome, asyncObjectBase);
      asyncObjectHome.read.call(3, 'kind').then(function(value) {
        check(value === 'object', 'sloppy async object method preserves boxed receiver and home object');
        print('async object super home object ok');
      }, function(error) {
        print('async object super rejected: ' + error);
      });
      ReceiverDerived.tag = 17;
      check(ReceiverDerived.readMark() === 17, 'static method home object');
      check(ReceiverDerived.readMark.call({tag: 19}) === 19, 'static method preserves borrowed receiver');
      check(ReceiverDerived.copied === 23 && ReceiverDerived.blockValue === 23, 'static initializers use class home object');
      var objectBase = { answer: 29 };
      var objectMethod = { read(k) { return super[k]; }, readConst() { return super.answer; } };
      Object.setPrototypeOf(objectMethod, objectBase);
      check(objectMethod.read('answer') === 29 && objectMethod.readConst() === 29, 'object method home object');
      check(objectMethod.read.call(Object.create({answer: 41}), 'answer') === 29, 'object method lookup ignores borrowed receiver prototype');
      class AccessorBase {
        get value() { return this._value; }
        set value(v) { this._value = v; }
      }
      class AccessorDerived extends AccessorBase {
        get value() { return super.value + 1; }
        set value(v) { super.value = v * 2; }
      }
      var accessor = new AccessorDerived(); accessor.value = 4;
      check(accessor._value === 8 && accessor.value === 9, 'class accessors carry home objects');
      var literalBase = {
        get value() { return this._value; },
        set value(v) { this._value = v; }
      };
      var literalHome = {
        get value() { return super.value + 1; },
        set value(v) { super.value = v * 2; }
      };
      Object.setPrototypeOf(literalHome, literalBase);
      literalHome.value = 5;
      check(literalHome._value === 10 && literalHome.value === 11, 'object literal accessors carry home objects');
      var objectSetterCalls = 0;
      var setterBase = { set answer(v) { this.saved = v; objectSetterCalls++; } };
      var setterHome = { write(k, v) { return super[k] = v; } };
      Object.setPrototypeOf(setterHome, setterBase);
      var setterReceiver = Object.create({ set answer(v) { throw new Error('wrong object setter'); } });
      check(setterHome.write.call(setterReceiver, 'answer', 37) === 37
        && setterReceiver.saved === 37 && objectSetterCalls === 1,
        'object method setter uses home object and borrowed receiver');
      var nullHome = {
        read(k) { return super[k()]; },
        write(rhs) { return super.value = rhs(); }
      };
      Object.setPrototypeOf(nullHome, null);
      var nullKeyCalls = 0, nullValueCalls = 0, nullReadThrew = false, nullWriteThrew = false;
      try { nullHome.read(function(){ nullKeyCalls++; return 'value'; }); }
      catch(e) { nullReadThrew = e instanceof TypeError; }
      try { nullHome.write(function(){ nullValueCalls++; return 1; }); }
      catch(e) { nullWriteThrew = e instanceof TypeError; }
      check(nullReadThrew && nullKeyCalls === 1, 'null super base reads after key conversion');
      check(nullWriteThrew && nullValueCalls === 1, 'null super base writes after RHS evaluation');
      print('computed super references ok');
    "#;

    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_function_tables: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "computed super references ok\nasync super home object ok\nasync object super home object ok\n"
        );
    }
}
