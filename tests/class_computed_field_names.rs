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
#[ignore = "private-name storage is currently keyed by spelling, so brand checks are not implemented"]
fn private_names_require_class_specific_brands() {
    let source = r#"
      var self = this;
      var computedNameThrew = false;
      try { class Invalid { #field = 'value'; [self.#field] = 'unreachable'; } }
      catch (error) { computedNameThrew = error instanceof TypeError; }
      if (!computedNameThrew) throw new Error('missing private brand check during computed name evaluation');

      class PrivateMethodOwner { #method() { return 'owner'; } }
      class PrivateMethodReader { read(value) { return value.#method(); } }
      var inheritedFakeBrandThrew = false;
      try { new PrivateMethodReader().read(Object.create(PrivateMethodOwner.prototype)); }
      catch (error) { inheritedFakeBrandThrew = error instanceof TypeError; }
      if (!inheritedFakeBrandThrew) throw new Error('private methods must not be inherited as brands');

      class PrivateFieldOwner { #same = 'owner'; }
      class PrivateFieldReader { read(value) { return value.#same; } }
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
