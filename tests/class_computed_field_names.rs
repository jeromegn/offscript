use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn computed_instance_field_names_are_evaluated_once_during_class_definition() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('computed instance field: ' + label); }

      var keyEvaluations = 0;
      class C { [++keyEvaluations] = 42; }
      var first = new C();
      var second = new C();
      check(keyEvaluations === 1 && first['1'] === 42 && second['1'] === 42,
        'evaluate and retain computed key once');

      function makeClass(value) {
        var localKey = 0;
        return [class { [++localKey] = value; }, function () { return localKey; }];
      }
      var left = makeClass('left');
      var right = makeClass('right');
      var Left = left[0], Right = right[0];
      check(left[1]() === 1 && right[1]() === 1, 'each class expression evaluates its key once');
      check(new Left()['1'] === 'left' && new Left()['1'] === 'left' &&
        new Right()['1'] === 'right' && new Right()['1'] === 'right',
        'each class retains its own captured key across instances');

      var order = '';
      function base() { order += 'e'; return class {}; }
      function instanceKey() { order += 'i'; return 'instance'; }
      function staticKey() { order += 's'; return 'static'; }
      var instanceInitializers = 0;
      function instanceValue() { instanceInitializers++; return { ok: true }; }
      class Ordered extends base() {
        [instanceKey()] = instanceValue();
        static [staticKey()] = 2;
      }
      var orderedFirst = new Ordered();
      var orderedSecond = new Ordered();
      check(order === 'eis' && orderedFirst.instance.ok && orderedSecond.instance.ok &&
        instanceInitializers === 2 && Ordered.static === 2,
        'heritage and computed element names keep source order');

      var laterElementRan = false;
      var thrown = {};
      var sameError = false;
      try {
        class Throwing {
          [function () { throw thrown; }()] = 1;
          static later = (laterElementRan = true);
        }
      } catch (error) { sameError = error === thrown; }
      check(sameError && !laterElementRan, 'throwing key aborts remaining class evaluation');

      print('computed instance field names ok');
    "#;
    let artifact = compile_javascript(source).expect("class field source compiles");
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "computed instance field names ok\n"
    );
}

#[test]
fn private_instance_fields_use_fresh_class_evaluation_brands() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('private instance field: ' + label); }
      function makeClass() {
        return class RepeatedClass {
          #x = 1;
          read(value) { return value.#x; }
          write(value, next) { value.#x = next; return value.#x; }
          writeInOrder(receiver, rhs) { receiver().#x = rhs(); }
        };
      }
      var First = makeClass();
      var Second = makeClass();
      var first = new First();
      var second = new Second();
      check(first.read(first) === 1 && second.read(second) === 1,
        'same class site keeps each evaluation brand on its own instances');
      check(first.write(first, 7) === 7 && first.read(first) === 7,
        'private fields support checked writes and reads');

      var crossEvaluationThrew = false;
      try { first.read(second); } catch (error) { crossEvaluationThrew = error instanceof TypeError; }
      check(crossEvaluationThrew, 're-evaluating one class expression creates a distinct brand');

      class SameNameA { #same = 'a'; read(value) { return value.#same; } }
      class SameNameB { #same = 'b'; read(value) { return value.#same; } }
      var sameNameThrew = false;
      try { new SameNameA().read(new SameNameB()); }
      catch (error) { sameNameThrew = error instanceof TypeError; }
      check(sameNameThrew, 'different class declarations do not alias same-spelled fields');

      var forged = Object.create(First.prototype);
      forged.x = 99;
      var fakeBrandThrew = false;
      try { first.read(forged); } catch (error) { fakeBrandThrew = error instanceof TypeError; }
      check(fakeBrandThrew, 'inherited prototype and public same-name properties do not forge a brand');
      check(Object.keys(first).length === 0, 'private slots are absent from public property enumeration');

      var outer = new (class Outer {
        #value = 4;
        #outer = 4;
        makeInner() {
          var savedOuter = this;
          try {
            return class {
              #value = 3;
              #inner = 3;
              read(value) { return value.#inner + savedOuter.#outer; }
              readShadow(value) { return value.#value; }
              readOuterThroughShadow() { return savedOuter.#value; }
            };
          } finally { this.finallyRan = true; }
        }
        readOuter() { return this.#value; }
      })();
      var Inner = outer.makeInner();
      var inner = new Inner();
      check(inner.read(inner) === 7 && inner.readShadow(inner) === 3 &&
        outer.readOuter() === 4 && outer.finallyRan,
        'nested private environments shadow names, preserve distinct outer access, and restore scope through finally');
      var shadowedOuterAccessThrew = false;
      try { inner.readOuterThroughShadow(); }
      catch (error) { shadowedOuterAccessThrew = error instanceof TypeError; }
      check(shadowedOuterAccessThrew,
        'an inner private name shadows the outer same-spelled name even for an outer receiver');
      function throwFromPrivateClassHeritage() { throw new Error('heritage'); }
      var failedClassFinallyRan = false;
      try {
        new (class extends throwFromPrivateClassHeritage() { #value = 1; })();
      } catch (error) {
        check(error instanceof Error, 'a failing private class heritage expression propagates');
      } finally {
        failedClassFinallyRan = true;
      }
      class AfterFailedPrivateClass { #value = 9; read() { return this.#value; } }
      check(failedClassFinallyRan && new AfterFailedPrivateClass().read() === 9,
        'failed anonymous private classes restore the lexical scope through finally');

      var order = '';
      function receiver() { order += 'r'; return first; }
      function rhs() { order += 'v'; return 8; }
      first.writeInOrder(receiver, rhs);
      check(order === 'rv' && first.read(first) === 8,
        'private assignment evaluates its receiver before the right hand side');

      var capturedThis;
      var alternateReturn = {};
      class ReturningObject {
        #value = 11;
        constructor() { capturedThis = this; return alternateReturn; }
        read(value) { return value.#value; }
      }
      check(new ReturningObject() === alternateReturn && new ReturningObject() === alternateReturn,
        'base constructors preserve an explicitly returned object');
      check((new ReturningObject(), capturedThis.read(capturedThis)) === 11,
        'fields brand the constructor receiver before the body can return another object');
      var returnedObjectUnbranded = false;
      try { capturedThis.read(alternateReturn); }
      catch (error) { returnedObjectUnbranded = error instanceof TypeError; }
      check(returnedObjectUnbranded, 'an alternate constructor result is not stamped with base fields');

      var uninitializedPrivateThrew = false;
      class OrderedPrivateFields {
        #first = this.readLater();
        #later = 2;
        readLater() { return this.#later; }
      }
      try { new OrderedPrivateFields(); }
      catch (error) { uninitializedPrivateThrew = error instanceof TypeError; }
      check(uninitializedPrivateThrew, 'a private field is branded only when its initializer reaches it');
      class UndefinedPrivateField { #value; read() { return this.#value; } }
      check(new UndefinedPrivateField().read() === undefined,
        'an initialized private field can store the undefined value');
      class MarkerLikePrivateFields {
        #four = 4;
        #five = 5;
        readFour() { return this.#four; }
        readFive() { return this.#five; }
        hasFour(value) { return #four in value; }
        hasFive(value) { return #five in value; }
      }
      var markerLike = new MarkerLikePrivateFields();
      check(markerLike.readFour() === 4 && markerLike.readFive() === 5 &&
        markerLike.hasFour(markerLike) && markerLike.hasFive(markerLike),
        'valid integer field values cannot collide with private slot state');

      var arrayDerived = new (class extends Array {
        #count = 5;
        count() { return this.#count; }
      })();
      check(arrayDerived.count() === 5 && arrayDerived.length === 0,
        'derived field brands can attach to an Array returned by super');

      class PrivateAccessorPair {
        #value = 2;
        get #adjusted() { return this.#value + 1; }
        set #adjusted(value) { this.#value = value - 1; }
        read() { return this.#adjusted; }
        write(value) { this.#adjusted = value; return this.#adjusted; }
      }
      var accessor = new PrivateAccessorPair();
      check(accessor.read() === 3 && accessor.write(10) === 10 && accessor.read() === 10,
        'private getter/setter pairs share one branded descriptor');

      var stampedReceiver = {};
      class PrivateStampBase {
        constructor() { return stampedReceiver; }
      }
      class PrivateMethodStamp extends PrivateStampBase {
        #method() { return 'method'; }
        get #pair() { return this.#value; }
        set #pair(value) { this.#value = value; }
        #value = 6;
        read() { return this.#method() + this.#pair; }
      }
      var stamped = new PrivateMethodStamp();
      check(stamped === stampedReceiver && PrivateMethodStamp.prototype.read.call(stamped) === 'method6',
        'private method and complementary accessor pair stamp a returned receiver');
      var duplicateMethodStampThrew = false;
      try { new PrivateMethodStamp(); }
      catch (error) { duplicateMethodStampThrew = error instanceof TypeError; }
      check(duplicateMethodStampThrew,
        'installing private method/accessor brands twice on one receiver throws');

      var fieldStampedReceiver = {};
      class PrivateFieldStampBase {
        constructor() { return fieldStampedReceiver; }
      }
      class PrivateFieldStamp extends PrivateFieldStampBase {
        #field = 9;
        read() { return this.#field; }
      }
      var fieldStamped = new PrivateFieldStamp();
      check(fieldStamped === fieldStampedReceiver &&
        PrivateFieldStamp.prototype.read.call(fieldStamped) === 9,
        'private field stamps a returned receiver once');
      var duplicateFieldStampThrew = false;
      try { new PrivateFieldStamp(); }
      catch (error) { duplicateFieldStampThrew = error instanceof TypeError; }
      check(duplicateFieldStampThrew, 'installing a private field twice on one receiver throws');

      class StaticPrivateElements {
        static #value = 12;
        static #method() { return this.#value; }
        static read() { return this.#method(); }
      }
      check(StaticPrivateElements.read() === 12,
        'private static fields and methods use the exact constructor brand');
      class StaticPrivateAccessorPair {
        static #value = 3;
        static get #pair() { return this.#value; }
        static set #pair(value) { this.#value = value; }
        static read() { return this.#pair; }
        static write(value) { this.#pair = value; }
      }
      StaticPrivateAccessorPair.write(8);
      check(StaticPrivateAccessorPair.read() === 8,
        'complementary static private getter/setter definitions share one brand');
      class StaticPrivateSubclass extends StaticPrivateElements {}
      var staticBrandThrew = false;
      try { StaticPrivateSubclass.read(); } catch (error) { staticBrandThrew = error instanceof TypeError; }
      check(staticBrandThrew, 'static private brands are not inherited');

      class PrivateBrandChecks {
        #field = 1;
        #method() {}
        static #staticField = 2;
        hasField(value) { return #field in value; }
        hasMethod(value) { return #method in value; }
        static hasStaticField(value) { return #staticField in value; }
      }
      var checked = new PrivateBrandChecks();
      var fakePrivateReceiver = Object.create(PrivateBrandChecks.prototype);
      check(checked.hasField(checked) && !checked.hasField(fakePrivateReceiver) &&
        checked.hasMethod(checked) && !checked.hasMethod(fakePrivateReceiver),
        'private in checks initialized own field and method brands');
      check(PrivateBrandChecks.hasStaticField(PrivateBrandChecks) &&
        !PrivateBrandChecks.hasStaticField(PrivateBrandChecks.prototype),
        'private in checks the exact static receiver');
      var SelfStampedClass;
      SelfStampedClass = class extends function() { return SelfStampedClass; } {
        static #staticValue = 1;
        #instanceValue = 2;
        static hasStatic(value) { return #staticValue in value; }
        static hasInstance(value) { return #instanceValue in value; }
      };
      new SelfStampedClass();
      check(SelfStampedClass.hasStatic(SelfStampedClass) &&
        SelfStampedClass.hasInstance(SelfStampedClass),
        'one object can carry both static and stamped instance brands for a class');
      var privateInPrimitiveThrew = false;
      try { checked.hasField(1); } catch (error) { privateInPrimitiveThrew = error instanceof TypeError; }
      check(privateInPrimitiveThrew, 'private in rejects primitive right operands');

      var constructorDefaultCount = 0;
      class ExplicitConstructorGuard {
        constructor(value = ++constructorDefaultCount) { this.value = value; }
      }
      class DefaultBaseConstructorGuard {}
      class DefaultDerivedConstructorGuard extends ExplicitConstructorGuard {}
      var BoundExplicitConstructorGuard = ExplicitConstructorGuard.bind(null);
      var BoundDefaultBaseConstructorGuard = DefaultBaseConstructorGuard.bind(null);
      var BoundDefaultDerivedConstructorGuard = DefaultDerivedConstructorGuard.bind(null);
      function classCallThrew(call) {
        try { call(); } catch (error) { return error instanceof TypeError; }
        return false;
      }
      check(classCallThrew(function() { ExplicitConstructorGuard(); }) &&
        classCallThrew(function() { ExplicitConstructorGuard.call(null); }) &&
        classCallThrew(function() { BoundExplicitConstructorGuard(); }) &&
        classCallThrew(function() { DefaultBaseConstructorGuard(); }) &&
        classCallThrew(function() { BoundDefaultBaseConstructorGuard(); }) &&
        classCallThrew(function() { DefaultDerivedConstructorGuard(); }) &&
        classCallThrew(function() { BoundDefaultDerivedConstructorGuard(); }) &&
        constructorDefaultCount === 0,
        'explicit, default, derived, call, and bound class calls reject missing new before defaults run');
      var explicitlyConstructed = new ExplicitConstructorGuard();
      var boundExplicitlyConstructed = new BoundExplicitConstructorGuard();
      var defaultBaseConstructed = new DefaultBaseConstructorGuard();
      var boundDefaultBaseConstructed = new BoundDefaultBaseConstructorGuard();
      var defaultDerivedConstructed = new DefaultDerivedConstructorGuard();
      var boundDefaultDerivedConstructed = new BoundDefaultDerivedConstructorGuard();
      check(explicitlyConstructed.value === 1 && boundExplicitlyConstructed.value === 2 &&
        defaultBaseConstructed instanceof DefaultBaseConstructorGuard &&
        boundDefaultBaseConstructed instanceof DefaultBaseConstructorGuard &&
        defaultDerivedConstructed.value === 3 &&
        boundDefaultDerivedConstructed.value === 4,
        'new and bound new preserve explicit, default, and derived class construction');
      print('private instance field brands ok');
    "#;
    let artifact = compile_javascript(source).expect("private instance field source compiles");
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "private instance field brands ok\n"
    );
}

#[test]
#[ignore = "explicit super() lowering is currently unimplemented"]
fn explicit_derived_computed_fields_run_after_super_before_constructor_continues() {
    let source = r#"
      var order = '';
      function base() {
        order += 'e';
        return class { constructor() { order += 'b'; } };
      }
      function key() { order += 'k'; return 'computed'; }
      class Derived extends base() {
        [key()] = (order += 'f', 7);
        constructor() {
          order += 'p';
          super();
          order += 'a';
          this.afterSuper = true;
        }
      }
      var instance = new Derived();
      if (order !== 'ekpbfa' || instance.computed !== 7 || !instance.afterSuper) {
        throw new Error('explicit derived instance field order is wrong: ' + order);
      }
      print('explicit derived computed fields ok');
    "#;
    let artifact = compile_javascript(source).expect("explicit derived class source compiles");
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "explicit derived computed fields ok\n"
    );
}

#[test]
fn private_names_require_class_specific_brands() {
    let source = r#"
      var self = this;
      var computedNameThrew = false;
      try { class Invalid { #field = 'value'; [self.#field] = 'unreachable'; } }
      catch (error) { computedNameThrew = error instanceof TypeError; }
      if (!computedNameThrew) throw new Error('missing private brand check during computed name evaluation');

      class PrivateMethodOwner { #method() { return 'owner'; } }
      class PrivateMethodReader { #method() { return 'reader'; } read(value) { return value.#method(); } }
      var inheritedFakeBrandThrew = false;
      try { new PrivateMethodReader().read(Object.create(PrivateMethodOwner.prototype)); }
      catch (error) { inheritedFakeBrandThrew = error instanceof TypeError; }
      if (!inheritedFakeBrandThrew) throw new Error('private methods must not be inherited as brands');

      class PrivateFieldOwner { #same = 'owner'; }
      class PrivateFieldReader { #same = 'reader'; read(value) { return value.#same; } }
      var unrelatedBrandThrew = false;
      try { new PrivateFieldReader().read(new PrivateFieldOwner()); }
      catch (error) { unrelatedBrandThrew = error instanceof TypeError; }
      if (!unrelatedBrandThrew) throw new Error('same-spelled private fields need distinct brands');
      print('private brands ok');
    "#;
    let artifact = compile_javascript(source).expect("private brand source compiles");
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "private brands ok\n"
    );
}
