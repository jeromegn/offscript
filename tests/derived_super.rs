use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn unsupported_derived_constructor_arrow_capture_is_rejected_explicitly() {
    let source = "class Base {} class Derived extends Base { constructor() { const capture = () => this; super(); capture(); } }";
    assert!(compile_javascript(source).is_err());
}

#[test]
fn unsupported_nested_derived_arrow_capture_is_rejected_explicitly() {
    let source = "class Base {} class Derived extends Base { constructor() { const capture = () => () => this; super(); capture()(); } }";
    assert!(compile_javascript(source).is_err());
}

#[test]
fn derived_constructor_allows_arrows_without_lexical_receiver_capture() {
    let source = r#"
      class Base {}
      class Derived extends Base {
        capture = () => this;
        constructor() {
          const value = () => 42;
          super();
          this.value = value();
        }
      }
      var instance = new Derived();
      print(instance.value + ':' + (instance.capture() === instance ? 'true' : 'false'));
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "42:true\n"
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
