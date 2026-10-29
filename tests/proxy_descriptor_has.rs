use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn descriptor_to_property_descriptor_observes_proxy_has_and_get() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var getter = function() { return 17; };

      var defineOrder = [];
      var defineDescriptor = new Proxy({ get: getter, configurable: true }, {
        has: function(target, key) {
          defineOrder.push('has:' + key);
          return Reflect.has(target, key);
        },
        get: function(target, key, receiver) {
          defineOrder.push('get:' + key);
          return Reflect.get(target, key, receiver);
        }
      });
      var defined = {};
      Object.defineProperty(defined, 'x', defineDescriptor);
      check(defined.x === 17 &&
        defineOrder.join(',') === 'has:enumerable,has:configurable,get:configurable,has:value,has:writable,has:get,get:get,has:set',
        'Object.defineProperty observes descriptor Proxy HasProperty/Get order');

      var falseGets = [];
      var falseDescriptor = new Proxy({ value: 8, configurable: true }, {
        has: function(target, key) {
          if (key === 'value') return false;
          return Reflect.has(target, key);
        },
        get: function(target, key, receiver) {
          falseGets.push(key);
          return Reflect.get(target, key, receiver);
        }
      });
      var falseTarget = {};
      Object.defineProperty(falseTarget, 'y', falseDescriptor);
      var falseResult = Object.getOwnPropertyDescriptor(falseTarget, 'y');
      check(falseResult.value === undefined && falseResult.configurable === true &&
        falseResult.writable === false && falseGets.join(',') === 'configurable',
        'false descriptor HasProperty suppresses Get and leaves field absent');

      var marker = {};
      var throwingDescriptor = new Proxy({}, {
        has: function(target, key) {
          if (key === 'get') throw marker;
          return false;
        }
      });
      var throwingTarget = {};
      var caught;
      try { Object.defineProperty(throwingTarget, 'z', throwingDescriptor); }
      catch (error) { caught = error; }
      check(caught === marker && !Object.prototype.hasOwnProperty.call(throwingTarget, 'z'),
        'abrupt descriptor Proxy HasProperty propagates before definition');

      var proxyOrder = [];
      var proxyDescriptor = new Proxy({ value: 23, configurable: true }, {
        has: function(target, key) {
          proxyOrder.push('has:' + key);
          return Reflect.has(target, key);
        },
        get: function(target, key, receiver) {
          proxyOrder.push('get:' + key);
          return Reflect.get(target, key, receiver);
        }
      });
      var descriptorTrapCalls = 0;
      var descriptorTarget = new Proxy({}, {
        getOwnPropertyDescriptor: function() {
          descriptorTrapCalls++;
          return proxyDescriptor;
        }
      });
      var reflectedDescriptor = Object.getOwnPropertyDescriptor(descriptorTarget, 'x');
      check(reflectedDescriptor.value === 23 && reflectedDescriptor.configurable === true &&
        descriptorTrapCalls === 1 &&
        proxyOrder.join(',') === 'has:enumerable,has:configurable,get:configurable,has:value,get:value,has:writable,has:get,has:set',
        'Proxy [[GetOwnProperty]] converts a Proxy trap result via HasProperty/Get');

      var inheritedOrder = [];
      var inheritedDescriptorPrototype = new Proxy({}, {
        has: function(target, key) {
          inheritedOrder.push('has:' + key);
          return key === 'get';
        },
        get: function(target, key) {
          inheritedOrder.push('get:' + key);
          return key === 'get' ? getter : undefined;
        }
      });
      var inheritedDescriptor = Object.create(inheritedDescriptorPrototype);
      var inheritedTarget = {};
      Object.defineProperty(inheritedTarget, 'inherited', inheritedDescriptor);
      check(inheritedTarget.inherited === 17 && inheritedOrder.join(',') ===
        'has:enumerable,has:configurable,has:value,has:writable,has:get,get:get,has:set',
        'descriptor HasProperty follows inherited Proxy prototype traps');
      print('Proxy descriptor HasProperty ok');
    "#;

    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "Proxy descriptor HasProperty ok\n"
    );
}
