use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn delete_super_throws_without_reading_or_converting_the_property() {
    let source = r#"
        var events = 0;
        var conversions = 0;
        var getterCalls = 0;
        var key = { toString: function() { conversions++; throw new Error('converted'); } };
        class Base { get value() { getterCalls++; return 1; } }
        var receiverKeyReads = 0;
        class Receiver extends Base {
          method() {
            try { delete super.value; } catch (e) { if (!(e instanceof ReferenceError)) throw e; events++; }
            try { delete super[(events++, key)]; } catch (e) { if (!(e instanceof ReferenceError)) throw e; events++; }
          }
        }
        new Receiver().method();
        if (events !== 3 || conversions !== 0 || getterCalls !== 0) throw new Error('super delete order');
        class ReceiverCheck extends Base { method() { delete super[this.key]; } }
        var alternateReceiver = {
          get key() { receiverKeyReads++; return key; },
          method: ReceiverCheck.prototype.method
        };
        try { alternateReceiver.method(); } catch (e) { if (!(e instanceof ReferenceError)) throw e; }
        if (receiverKeyReads !== 1 || conversions !== 0) throw new Error('super delete receiver');
        var C = class extends Object {
          static method() { delete super.value; }
        };
        Object.setPrototypeOf(C, null);
        try { C.method(); throw new Error('missing error'); }
        catch (e) { if (!(e instanceof ReferenceError)) throw e; }
        print('delete super ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "delete super ok\n"
    );
}

#[test]
fn delete_super_in_derived_constructor_is_rejected_until_this_binding_is_tracked() {
    for source in [
        r#"class Base {} class Derived extends Base { constructor() { delete super[(globalThis.sideEffect = 1)]; } }"#,
        r#"class Base {} class Derived extends Base { constructor() { let closure = () => delete super[(globalThis.sideEffect = 1)]; } }"#,
        r#"class Base {} class Derived extends Base { constructor() { let closure = () => () => delete super[(globalThis.sideEffect = 1)]; } }"#,
        r#"class Base {} let Derived = class extends Base { constructor() { delete super[(globalThis.sideEffect = 1)]; } };"#,
        r#"class Base {} let Derived = class extends Base { constructor() { let closure = () => delete super[(globalThis.sideEffect = 1)]; } };"#,
        r#"class Base {} class Derived extends Base { constructor() { class Inner { [delete super[(globalThis.sideEffect = 1)]]() {} } } }"#,
    ] {
        let error = match compile_javascript(source) {
            Ok(_) => panic!("unsupported derived constructor delete unexpectedly compiled"),
            Err(error) => error.to_string(),
        };
        assert!(
            error.contains("delete super in derived constructors"),
            "{error}"
        );
    }
}

#[test]
fn delete_super_in_nested_class_methods_keeps_its_own_home_object_context() {
    let source = r#"
        function check(value, message) { if (!value) throw new Error(message); }
        var keyEvaluations = 0;
        class Base {}
        class Derived extends Base {
          constructor() {
            const invoke = () => {
              class Local extends Base {
                method() {
                  try { delete super[(keyEvaluations++, 'value')]; }
                  catch (error) { return error instanceof ReferenceError; }
                  return false;
                }
              }
              return new Local().method();
            };
            super();
            this.result = invoke();
          }
        }
        const instance = new Derived();
        check(instance.result && keyEvaluations === 1,
          'nested class method retains its own super delete order');
        print('nested class super delete ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "nested class super delete ok\n"
    );
}

#[test]
fn delete_super_preflight_keeps_class_traversal_scoped() {
    for source in [
        "class C extends eval('Base') {}",
        "class Base {} class C extends Base { constructor(value = eval('')) {} }",
    ] {
        let error = match compile_javascript(source) {
            Ok(_) => panic!("unsupported eval unexpectedly compiled"),
            Err(error) => error.to_string(),
        };
        assert!(
            error.contains("unsupported JavaScript lowering: eval"),
            "{error}"
        );
    }
}
