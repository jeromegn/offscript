use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn derived_constructor_arrows_share_the_uninitialized_lexical_context() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      class Base { receiver() { return this; } }
      class Derived extends Base {
        #fieldArrow = () => this;
        fieldArrow = () => this;
        fieldAtInit = (() => this)();
        constructor() {
          const receiver = () => this;
          const superReceiver = () => super.receiver();
          const nestedReceiver = () => () => this;
          const nestedSuperReceiver = () => () => super.receiver();
          const target = () => new.target;
          const targetDefault = (value = new.target) => value;
          let earlyThis = false;
          let earlySuper = false;
          try { receiver(); } catch (error) { earlyThis = error instanceof ReferenceError; }
          try { superReceiver(); } catch (error) { earlySuper = error instanceof ReferenceError; }
          check(earlyThis && earlySuper, 'captured this and super receiver stay uninitialized before super');
          check(target() === new.target, 'new.target is captured before super');
          super();
          this.receiver = receiver;
          this.superReceiver = superReceiver;
          this.nestedReceiver = nestedReceiver;
          this.nestedSuperReceiver = nestedSuperReceiver;
          this.target = target;
          this.targetDefault = targetDefault;
        }
        privateFieldArrow() { return this.#fieldArrow(); }
      }
      class AlternateTarget {}
      const ordinary = new Derived();
      const alternate = Reflect.construct(Derived, [], AlternateTarget);
      check(ordinary.receiver() === ordinary && ordinary.superReceiver() === ordinary,
        'arrows created before super observe initialized this and lexical super');
      check(ordinary.nestedReceiver()() === ordinary,
        'nested arrows share the same later-initialized receiver');
      check(ordinary.nestedSuperReceiver()() === ordinary,
        'nested arrows preserve lexical super and the initialized receiver');
      check(ordinary.target() === Derived && alternate.target() === AlternateTarget,
        'captured new.target follows Reflect.construct');
      check(ordinary.targetDefault() === Derived && alternate.targetDefault() === AlternateTarget,
        'captured new.target is available in arrow parameter defaults');
      check(ordinary.fieldArrow() === ordinary && ordinary.privateFieldArrow() === ordinary,
        'field and private-field initializer arrows receive the initialized instance');
      check(ordinary.fieldAtInit === ordinary,
        'an immediately invoked field-initializer arrow sees the constructed receiver');

      let probeArrow, thisDuringProbeField, thisDuringProbeConstructor;
      class ProbeBase {
        constructor(probe) {
          let threw = false;
          try { probe(); } catch (error) { threw = error instanceof ReferenceError; }
          check(threw, 'base construction cannot access derived this before BindThisValue');
        }
      }
      class ProbeDerived extends ProbeBase {
        field = (thisDuringProbeField = this, probeArrow());
        constructor() {
          probeArrow = () => this;
          super(probeArrow);
          thisDuringProbeConstructor = this;
        }
      }
      const probeInstance = new ProbeDerived();
      check(thisDuringProbeField === probeInstance && probeArrow() === probeInstance &&
        thisDuringProbeConstructor === probeInstance,
        'the same early-created arrow observes this after super and during field initialization');

      class ParameterDerived extends Base {
        constructor(capture = () => [this, new.target]) {
          super();
          this.capture = capture;
        }
      }
      const parameterInstance = new ParameterDerived();
      const parameterCapture = parameterInstance.capture();
      check(parameterCapture[0] === parameterInstance && parameterCapture[1] === ParameterDerived,
        'arrow defaults created before super capture lexical state');
      print('derived lexical arrows ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "derived lexical arrows ok\n"
    );
}

#[test]
fn ordinary_functions_inside_derived_arrows_keep_their_own_context() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      class Base {}
      class Derived extends Base {
        constructor() {
          const arrow = () => function () { return this; };
          super();
          this.makeOrdinary = arrow;
        }
      }
      const instance = new Derived();
      const ordinary = instance.makeOrdinary()();
      check(ordinary === undefined, 'nested ordinary function gets its own this binding');
      print('derived ordinary nested context ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "derived ordinary nested context ok\n"
    );
}

#[test]
fn ordinary_function_arrows_keep_lexical_new_target() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      function F() {
        const capture = () => () => new.target;
        return capture()();
      }
      check(F() === undefined && new F() === F,
        'new.target remains lexical through nested arrows in ordinary functions');
      print('ordinary arrow new.target ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "ordinary arrow new.target ok\n"
    );
}

#[test]
fn strict_function_arrow_preserves_undefined_lexical_receiver_and_new_target() {
    let source = r#"
      'use strict';
      function f() { return () => [this, new.target]; }
      const result = f()();
      if (result[0] !== undefined || result[1] !== undefined) {
        throw new Error('strict lexical undefined was treated as derived-this TDZ');
      }
      print('strict lexical undefined ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "strict lexical undefined ok\n"
    );
}

#[test]
fn strict_async_function_arrow_preserves_undefined_lexical_receiver_and_new_target() {
    let source = r#"
      'use strict';
      function f() {
        return async () => {
          await Promise.resolve();
          return [this, new.target];
        };
      }
      f()().then(value => {
        if (value[0] !== undefined || value[1] !== undefined) {
          throw new Error('strict async lexical undefined was treated as derived-this TDZ');
        }
        print('strict async lexical undefined ok');
      }, error => { throw error; });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "strict async lexical undefined ok\n"
    );
}

#[test]
fn async_derived_arrows_retain_lexical_context_after_await() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      class Base {}
      class Derived extends Base {
        constructor() {
          const capture = async () => {
            await Promise.resolve(1);
            return [this, new.target];
          };
          const nestedCapture = () => async () => {
            await Promise.resolve(2);
            return [this, new.target];
          };
          super();
          this.capture = capture;
          this.captured = capture.call({ ignored: true });
          this.nestedCaptured = nestedCapture()();
        }
      }
      class AlternateTarget {}
      const ordinary = new Derived();
      const alternate = Reflect.construct(Derived, [], AlternateTarget);
      let rejectedConstruction = false;
      try { new ordinary.capture(); } catch (error) { rejectedConstruction = error instanceof TypeError; }
      check(rejectedConstruction, 'captured async arrow remains non-constructible');
      Promise.all([ordinary.captured, alternate.captured, ordinary.nestedCaptured, alternate.nestedCaptured]).then(function(values) {
        check(values[0][0] === ordinary && values[0][1] === Derived,
          'async arrow retains this and new.target across await and .call');
        check(values[1][0] === alternate && values[1][1] === AlternateTarget,
          'async arrow retains alternate new.target across await');
        check(values[2][0] === ordinary && values[2][1] === Derived &&
          values[3][0] === alternate && values[3][1] === AlternateTarget,
          'nested async callback arrows preserve lexical constructor state');
        print('async derived lexical arrow ok');
      }, function(error) { throw error; });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async derived lexical arrow ok\n"
    );
}

#[test]
fn super_constructor_calls_inside_arrows_remain_explicitly_unsupported() {
    let source = "class Base {} class Derived extends Base { constructor() { const call = () => super(); call(); } }";
    let error = match compile_javascript(source) {
        Ok(_) => panic!("super() inside an arrow unexpectedly compiled"),
        Err(error) => error.to_string(),
    };
    assert!(
        error.contains("super constructor calls outside supported derived constructors"),
        "unexpected diagnostic: {error}"
    );
}

#[test]
fn derived_constructor_allows_arrows_without_lexical_receiver_capture() {
    let source = r#"
      class Base {
        constructor(probe) {
          if (probe() !== 42) throw new Error('no-capture arrow used an early receiver');
        }
      }
      class Derived extends Base {
        constructor() {
          const value = () => 42;
          const makeOrdinary = () => function () { return this; };
          super(value);
          this.value = value();
          this.makeOrdinary = makeOrdinary;
        }
      }
      var instance = new Derived();
      var receiver = {};
      if (instance.makeOrdinary().call(receiver) !== receiver) {
        throw new Error('ordinary function boundary did not preserve its own receiver');
      }
      print(instance.value + ':true');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        artifact.wat.matches("call $fs_ensure_derived_this_cell").count(),
        0,
        "arrows with no lexical constructor captures do not allocate a context cell"
    );
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "42:true\n"
    );
}

#[test]
fn nested_derived_arrows_share_one_captured_context_cell() {
    let source = r#"
      class Base {}
      class Derived extends Base {
        constructor() {
          const capture = () => () => this;
          super();
          this.capture = capture;
        }
      }
      const instance = new Derived();
      if (instance.capture()() !== instance) throw new Error('nested lexical this capture');
      print('nested derived capture ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        artifact.wat.matches("call $fs_ensure_derived_this_cell").count(),
        1,
        "the outer nested arrow creates one shared context cell"
    );
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "nested derived capture ok\n"
    );
}

#[test]
fn derived_arrow_super_assignment_uses_the_lexical_receiver_once() {
    let source = r#"
      class Base {
        set value(value) { this.assigned = value; }
      }
      class Derived extends Base {
        constructor() {
          const assign = value => super[('value')]=value;
          super();
          this.assign = assign;
        }
      }
      const instance = new Derived();
      instance.assign(17);
      if (instance.assigned !== 17) throw new Error('super setter did not receive derived this');
      print('derived super assignment ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "derived super assignment ok\n"
    );
}

#[test]
fn optional_call_spread_remains_supported() {
    let source = r#"
      function call(target, values) { return target?.(...values) ?? 0; }
      print(call((a, b) => a + b, [2, 3]));
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "5\n");
}

#[test]
fn explicit_super_forwards_arguments_and_preserves_derived_construction() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var trace = [];
      class Base {
        constructor(a, b) { trace.push(a + b); this.base = a; }
      }
      class Derived extends Base {
        field = (trace.push('field'), 9);
        constructor(...args) { super(...args); function ordinary() { return this; } this.ordinary = ordinary; this.derived = this.field; }
      }
      var value = new Derived(4, 5);
      check(trace.join(',') === '9,field', 'spread arguments and field order');
      check(value.base === 4 && value.derived === 9 && value instanceof Derived && value instanceof Base,
        'derived receiver and prototype');
      check(value.constructor === Derived, 'constructor prototype');
      var detached = value.ordinary;
      check(detached() === undefined, 'ordinary nested function keeps its own this binding');
      print('explicit super basic ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "explicit super basic ok\n"
    );
}

#[test]
fn explicit_super_uses_immediate_superclass_and_new_target() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var seen;
      class A { constructor() { seen = new.target; this.a = 1; } }
      class B extends A { constructor() { super(); this.b = 2; } }
      class C extends B { constructor() { super(); this.c = 3; } }
      var value = new C();
      check(seen === C && value.a === 1 && value.b === 2 && value.c === 3,
        'super chain keeps original new.target and each level');

      class DefaultA extends A {}
      class DefaultB extends DefaultA {}
      class DefaultC extends DefaultB {}
      var defaultChain = new DefaultC();
      check(defaultChain.a === 1 && defaultChain instanceof DefaultC &&
        defaultChain instanceof DefaultB && defaultChain instanceof DefaultA,
        'default derived constructors defer allocation through multiple levels');

      var replacementPrototype = { marker: true };
      function AlternateTarget() {}
      AlternateTarget.prototype = {};
      class PrototypeBase { constructor() { this.correctPrototype = Object.getPrototypeOf(this) === replacementPrototype; } }
      class PrototypeDerived extends PrototypeBase {
        constructor() { super((AlternateTarget.prototype = replacementPrototype, 0)); }
      }
      var prototypeValue = Reflect.construct(PrototypeDerived, [], AlternateTarget);
      check(prototypeValue.correctPrototype && Object.getPrototypeOf(prototypeValue) === replacementPrototype,
        'super reads new.target.prototype after evaluating arguments');

      var reflectSeen;
      function PlainTarget() { reflectSeen = new.target; this.plain = true; }
      function PlainNewTarget() {}
      PlainNewTarget.prototype = replacementPrototype;
      var plain = Reflect.construct(PlainTarget, [], PlainNewTarget);
      check(reflectSeen === PlainNewTarget && plain.plain && Object.getPrototypeOf(plain) === replacementPrototype,
        'plain Reflect.construct retains distinct new.target');

      function BoundNewTarget() {}
      var boundTargetPrototype = { bound: true };
      var BoundWrapper = BoundNewTarget.bind(null);
      BoundWrapper.prototype = boundTargetPrototype;
      class BoundNewTargetBase {}
      class BoundNewTargetDerived extends BoundNewTargetBase { constructor() { super(); } }
      var boundValue = Reflect.construct(BoundNewTargetDerived, [], BoundWrapper);
      check(Object.getPrototypeOf(boundValue) === boundTargetPrototype,
        'distinct bound newTarget uses its own prototype property');
      print('explicit super chain ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "explicit super chain ok\n"
    );
}

#[test]
fn explicit_super_defers_proxy_new_target_prototype_reads_until_construction() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var order = [];
      function NewTarget() {}
      var proxyTarget = new Proxy(NewTarget, {
        get: function(target, key, receiver) {
          if (key === 'prototype') order.push('prototype');
          return Reflect.get(target, key, receiver);
        }
      });
      class Base { constructor() { order.push('base'); } }
      class Derived extends Base { constructor() { super((order.push('argument'), 1)); } }
      Reflect.construct(Derived, [], proxyTarget);
      check(order.join(',') === 'argument,prototype,base', 'newTarget prototype is read after super arguments');

      order.length = 0;
      class ReturnsObject extends Base { constructor() { return { ok: true }; } }
      var result = Reflect.construct(ReturnsObject, [], proxyTarget);
      check(result.ok && order.length === 0, 'object return before super does not read newTarget.prototype');
      print('explicit super newTarget order ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "explicit super newTarget order ok\n"
    );
}

#[test]
fn explicit_super_supports_builtin_and_proxy_superclasses() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      class ArrayDerived extends Array {
        constructor(...values) { super(...values); this.extra = 7; }
      }
      var array = new ArrayDerived(2, 3);
      check(Array.isArray(array) && array.length === 2 && array[0] === 2 &&
        array.extra === 7 && array instanceof ArrayDerived,
        'builtin Array construction uses new.target');

      class DerivedError extends Error {
        constructor() { super('derived failure'); this.extra = 9; }
      }
      var error = new DerivedError();
      check(error instanceof DerivedError && error instanceof Error &&
        error.message === 'derived failure' && error.extra === 9,
        'native Error superclass receives the allocated receiver');

      var order = [];
      class Base { constructor(value) { order.push('base:' + value); this.value = value; } }
      var ProxyBase = new Proxy(Base, {
        construct: function(target, args, newTarget) {
          order.push('proxy');
          return Reflect.construct(target, args, newTarget);
        }
      });
      class ProxyDerived extends ProxyBase {
        field = 4;
        constructor() { super((order.push('argument'), 8)); }
      }
      var value = new ProxyDerived();
      check(order.join(',') === 'argument,proxy,base:8' && value.value === 8 &&
        value.field === 4 && value instanceof ProxyDerived,
        'proxy superclass construct trap receives the deferred construction');

      class Middle extends Base {}
      var TransparentMiddle = new Proxy(Middle, {});
      class Outer extends TransparentMiddle {}
      var outer = new Outer();
      check(outer.value === undefined && outer instanceof Outer && outer instanceof Middle,
        'transparent proxy superclass defers through a derived target');
      print('explicit super builtin and proxy ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "explicit super builtin and proxy ok\n"
    );
}

#[test]
fn derived_receiver_deferral_fast_path_preserves_bound_and_proxy_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var order = [];
      function Base(value) { order.push('base'); this.value = value; }
      var ProxyBase = new Proxy(Base, {
        construct: function(target, args, newTarget) {
          order.push('proxy');
          if (args[0] === 9) return { replacement: true };
          return Reflect.construct(target, args, newTarget);
        }
      });
      var BoundProxyBase = ProxyBase.bind(null);
      BoundProxyBase.prototype = Base.prototype;
      function NewTarget() {}
      var ObservedNewTarget = new Proxy(NewTarget, {
        get: function(target, key, receiver) {
          if (key === 'prototype') order.push('prototype');
          return Reflect.get(target, key, receiver);
        }
      });
      class Derived extends BoundProxyBase {
        field = (order.push('field'), 4);
        constructor(value) { super((order.push('argument'), value)); }
      }
      var value = Reflect.construct(Derived, [1], ObservedNewTarget);
      check(order.join(',') === 'argument,proxy,prototype,base,field' &&
        value.value === 1 && value.field === 4,
        'bound proxy superclass defers allocation until its construct trap forwards');

      order.length = 0;
      var replacement = Reflect.construct(Derived, [9], ObservedNewTarget);
      check(order.join(',') === 'argument,proxy,field' && replacement.replacement &&
        replacement.field === 4,
        'bound proxy returning an object does not read newTarget.prototype');

      class Inner extends Base {}
      var BoundInner = Inner.bind(null);
      BoundInner.prototype = Inner.prototype;
      class Outer extends BoundInner {
        field = 8;
        constructor() { super(3); }
      }
      var chained = new Outer();
      check(chained.value === 3 && chained.field === 8 &&
        Object.getPrototypeOf(chained) === Outer.prototype,
        'bound derived superclass keeps deferred receiver and new.target');
      print('bound deferral semantics ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "bound deferral semantics ok\n"
    );
}

#[test]
fn explicit_super_initializes_fields_in_control_flow_and_replacement_receivers() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      class Base { constructor() {} }
      class Conditional extends Base {
        field = 4;
        #secret = 5;
        constructor(flag) { if (flag) super(); else super(); }
        total() { return this.field + this.#secret; }
      }
      class Tried extends Base {
        field = 8;
        #secret = 9;
        constructor() { try { super(); } catch (error) { throw error; } }
        total() { return this.field + this.#secret; }
      }
      var yes = new Conditional(true), no = new Conditional(false), tried = new Tried();
      check(yes.total() === 9 && no.total() === 9 && tried.total() === 17,
        'public/private initialization at nested super call sites');

      var fieldRuns = 0, baseFailure = {};
      class ThrowingBase { constructor() { throw baseFailure; } }
      class NeverInitialized extends ThrowingBase {
        field = (fieldRuns++, 1);
        constructor() { super(); }
      }
      var gotBaseFailure;
      try { new NeverInitialized(); } catch (error) { gotBaseFailure = error; }
      check(gotBaseFailure === baseFailure && fieldRuns === 0, 'base throw skips derived fields');

      var fieldFailure = {};
      class ThrowingField extends Base {
        field = (() => { throw fieldFailure; })();
        constructor() { super(); }
      }
      var gotFieldFailure;
      try { new ThrowingField(); } catch (error) { gotFieldFailure = error; }
      check(gotFieldFailure === fieldFailure, 'field initializer throw propagates after super');

      var retries = 0;
      class FlakyBase { constructor() { if (++retries === 1) throw baseFailure; } }
      class Retry extends FlakyBase {
        field = retries;
        constructor() { try { super(); } catch (error) {} super(); }
      }
      var retry = new Retry();
      check(retries === 2 && retry.field === 2, 'failed super leaves this uninitialized and fields run after retry');

      var replacement = {};
      class ReplacingBase { constructor() { return replacement; } }
      class ReplacingDerived extends ReplacingBase {
        field = 12;
        constructor() { super(); this.after = this.field + 1; }
      }
      var replaced = new ReplacingDerived();
      check(replaced === replacement && replaced.field === 12 && replaced.after === 13,
        'base constructor object replacement receives derived fields');
      print('explicit super fields ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "explicit super fields ok\n"
    );
}

#[test]
fn explicit_super_enforces_this_and_return_rules() {
    let source = r#"
      function throws(fn, Constructor) { try { fn(); } catch (error) { return error instanceof Constructor; } return false; }
      var baseCalls = 0;
      var baseReceivers = [];
      class Base { constructor() { baseCalls++; baseReceivers.push(this); } }
      class BeforeThis extends Base { constructor() { this.x = 1; super(); } }
      class BeforeSuperProperty extends Base { constructor() { super.value; super(); } }
      class CaughtBeforeThis extends Base { constructor() { try { this.x; } catch (error) { if (!(error instanceof ReferenceError)) throw error; } super(); this.ok = true; } }
      class Twice extends Base { constructor() { super(); super(); } }
      class Missing extends Base { constructor() {} }
      class PrimitiveReturn extends Base { constructor() { return 1; } }
      class NullReturnBeforeSuper extends Base { constructor() { return null; } }
      class NullReturnAfterSuper extends Base { constructor() { super(); return null; } }
      class NumberReturnAfterSuper extends Base { constructor() { super(); return 1; } }
      class UndefinedReturnBeforeSuper extends Base { constructor() { return undefined; } }
      class UndefinedReturnAfterSuper extends Base { constructor() { super(); return undefined; } }
      class ObjectReturn extends Base { constructor() { return {ok: true}; } }
      class FinallyOverridesPrimitive extends Base { constructor() { try { return 1; } finally { return {ok: true}; } } }
      if (!throws(function(){ new BeforeThis(); }, ReferenceError)) throw new Error('this before super');
      if (!throws(function(){ new BeforeSuperProperty(); }, ReferenceError)) throw new Error('super property before super');
      if (!new CaughtBeforeThis().ok) throw new Error('caught pre-super this leaves binding uninitialized');
      baseCalls = 0; baseReceivers = [];
      if (!throws(function(){ new Twice(); }, ReferenceError)) throw new Error('duplicate super');
      if (baseCalls !== 2) throw new Error('duplicate super call ordering');
      if (baseReceivers[0] === baseReceivers[1]) throw new Error('duplicate super constructs before binding error');
      if (!throws(function(){ new Missing(); }, ReferenceError)) throw new Error('missing super');
      if (!throws(function(){ new PrimitiveReturn(); }, TypeError)) throw new Error('primitive return before super');
      if (!throws(function(){ new NullReturnBeforeSuper(); }, TypeError)) throw new Error('null return before super');
      if (!throws(function(){ new NullReturnAfterSuper(); }, TypeError)) throw new Error('null return after super');
      if (!throws(function(){ new NumberReturnAfterSuper(); }, TypeError)) throw new Error('number return after super');
      if (!throws(function(){ new UndefinedReturnBeforeSuper(); }, ReferenceError)) throw new Error('undefined return before super');
      if (!(new UndefinedReturnAfterSuper() instanceof UndefinedReturnAfterSuper)) throw new Error('undefined return after super');
      if (!new ObjectReturn().ok) throw new Error('object return before super');
      if (!new FinallyOverridesPrimitive().ok) throw new Error('finally return override');
      print('explicit super errors ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "explicit super errors ok\n"
    );
}
