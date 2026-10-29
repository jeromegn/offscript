use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn proxy_reflects_traps_invariants_call_construct_and_revocation() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Proxy: ' + message); }
      var target = { value: 4 };
      var log = [];
      var proxy = new Proxy(target, {
        get: function (t, key, receiver) { log.push('get:' + key); return Reflect.get(t, key, receiver) + 1; },
        set: function (t, key, value, receiver) { log.push('set:' + key); return Reflect.set(t, key, value, receiver); },
        has: function (t, key) { log.push('has:' + key); return Reflect.has(t, key); },
        deleteProperty: function (t, key) { log.push('delete:' + key); return Reflect.deleteProperty(t, key); },
        ownKeys: function (t) { log.push('keys'); return Reflect.ownKeys(t); },
        defineProperty: function (t, key, descriptor) { log.push('define:' + key); return Reflect.defineProperty(t, key, descriptor); },
        getOwnPropertyDescriptor: function (t, key) { return Reflect.getOwnPropertyDescriptor(t, key); }
      });
      check(proxy.value === 5 && 'value' in proxy, 'get and has traps');
      proxy.other = 9;
      check(target.other === 9, 'set trap writes through to target');
      check(delete proxy.other, 'delete trap returns true');
      check(Reflect.ownKeys(proxy).join(',') === 'value', 'ownKeys trap');
      Object.defineProperty(proxy, 'newKey', { value: 3, configurable: true, enumerable: true });
      check(Object.keys(proxy).join(',') === 'value,newKey', 'Object.keys uses proxy keys and descriptors');
      check(Object.getOwnPropertyNames(proxy).join(',') === 'value,newKey', 'Object.getOwnPropertyNames uses proxy keys');
      Object.freeze(proxy);
      check(Object.isFrozen(proxy) && Object.isFrozen(target), 'freeze and integrity queries use proxy operations');
      check(log.join(',') === 'get:value,has:value,set:other,define:other,delete:other,keys,define:newKey,keys,keys,keys,define:value,define:newKey,keys',
        'traps run in order: ' + log.join(','));
      var symbolKey = Symbol('copy');
      var ownKeysCalls = 0;
      var copySource = { text: 6 };
      copySource[symbolKey] = 8;
      var copyProxy = new Proxy(copySource, {
        ownKeys: function (t) { ownKeysCalls += 1; return Reflect.ownKeys(t); },
        getOwnPropertyDescriptor: function (t, key) { return Reflect.getOwnPropertyDescriptor(t, key); },
        get: function (t, key, receiver) { return Reflect.get(t, key, receiver); }
      });
      check(Object.getOwnPropertySymbols(copyProxy)[0] === symbolKey && ownKeysCalls === 1,
        'Object.getOwnPropertySymbols uses proxy ownKeys');
      ownKeysCalls = 0;
      var descriptors = Object.getOwnPropertyDescriptors(copyProxy);
      check(ownKeysCalls === 1 && descriptors.text.value === 6 && descriptors[symbolKey].value === 8,
        'Object.getOwnPropertyDescriptors includes proxy symbols');
      ownKeysCalls = 0;
      var copied = Object.assign({}, copyProxy);
      check(ownKeysCalls === 1 && copied.text === 6 && copied[symbolKey] === 8,
        'Object.assign snapshots proxy string and symbol keys once');
      var keyOrder = [];
      var orderedProxy = new Proxy(copySource, {
        ownKeys: function () { return [symbolKey, 'text']; },
        getOwnPropertyDescriptor: function (t, key) { return Reflect.getOwnPropertyDescriptor(t, key); },
        get: function (t, key, receiver) {
          keyOrder.push(key === symbolKey ? 'symbol' : 'text');
          return Reflect.get(t, key, receiver);
        }
      });
      Object.assign({}, orderedProxy);
      check(keyOrder.join(',') === 'symbol,text', 'Object.assign preserves proxy key order');
      ownKeysCalls = 0;
      var spreadCopy = { ...copyProxy };
      check(ownKeysCalls === 1 && spreadCopy.text === 6 && spreadCopy[symbolKey] === 8,
        'object spread snapshots proxy string and symbol keys once');

      var fixed = {};
      Object.defineProperty(fixed, 'x', { value: 1, writable: false, configurable: false });
      var invalidGet = new Proxy(fixed, { get: function () { return 2; } });
      var invariantError = false;
      try { invalidGet.x; } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'get invariant');
      var revokeDuringGet;
      revokeDuringGet = Proxy.revocable(fixed, {
        get: function () { revokeDuringGet.revoke(); return 2; }
      });
      invariantError = false;
      try { revokeDuringGet.proxy.x; } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'get invariant uses target snapshot after self-revocation');
      var hidden = new Proxy(fixed, { has: function () { return false; } });
      invariantError = false;
      try { 'x' in hidden; } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'has invariant');
      var invalidSet = new Proxy(fixed, { set: function () { return true; } });
      invariantError = false;
      try { Reflect.set(invalidSet, 'x', 2); } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'set invariant');
      var invalidDelete = new Proxy(fixed, { deleteProperty: function () { return true; } });
      invariantError = false;
      try { Reflect.deleteProperty(invalidDelete, 'x'); } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'delete invariant');
      var invalidDefine = new Proxy(fixed, { defineProperty: function () { return true; } });
      invariantError = false;
      try { Reflect.defineProperty(invalidDefine, 'x', { value: 2 }); } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'defineProperty invariant');
      var badKeys = new Proxy(fixed, { ownKeys: function () { return []; } });
      invariantError = false;
      try { Reflect.ownKeys(badKeys); } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'ownKeys invariant');
      check(Array.isArray(new Proxy([], {})), 'Array.isArray follows proxy targets');
      var dishonestPrevent = new Proxy({}, { preventExtensions: function () { return true; } });
      invariantError = false;
      try { Reflect.preventExtensions(dishonestPrevent); } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'preventExtensions invariant');
      var changingTarget = {};
      var changingExtensibility = new Proxy(changingTarget, {
        isExtensible: function (target) { Object.preventExtensions(target); return false; }
      });
      check(Reflect.isExtensible(changingExtensibility) === false && !Object.isExtensible(changingTarget),
        'isExtensible trap result is compared after target mutation');
      var nonExtensible = Object.preventExtensions({ a: 1 });
      var extraKey = new Proxy(nonExtensible, { ownKeys: function () { return ['a', 'b']; } });
      invariantError = false;
      try { Reflect.ownKeys(extraKey); } catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'ownKeys exact-set invariant');

      var callableHandler = {
        apply: function (target, receiver, args) {
          check(this === callableHandler, 'apply trap receiver is handler');
          return Reflect.apply(target, receiver, args) * 2;
        }
      };
      var callable = new Proxy(function (a) { return this.base + a; }, callableHandler);
      check(Reflect.apply(callable, { base: 3 }, [4]) === 14, 'call trap and receiver');
      var constructible = new Proxy(function (value) { this.value = value; }, {
        construct: function (target, args, newTarget) { return { value: args[0], newTarget: newTarget }; }
      });
      var made = Reflect.construct(constructible, [7]);
      check(made.value === 7 && made.newTarget === constructible, 'construct trap and newTarget');
      function Store(value) { this.value = value; }
      var forwardedConstructor = new Proxy(Store, {});
      var forwardedInstance = new forwardedConstructor(11);
      check(forwardedInstance.value === 11 && forwardedInstance instanceof forwardedConstructor,
        'construct fallback preserves proxy newTarget prototype');
      var nonConstructible = new Proxy(() => 1, {});
      var constructError = false;
      try { Reflect.construct(nonConstructible, []); } catch (error) { constructError = error instanceof TypeError; }
      check(constructError, 'target constructibility is preserved');

      var revocable = Proxy.revocable({}, {});
      check(typeof revocable.proxy === 'object' && typeof revocable.revoke === 'function', 'revocable result');
      revocable.revoke();
      revocable.revoke();
      check(typeof revocable.proxy === 'object', 'revocation preserves typeof');
      var revokedError = false;
      try { revocable.proxy.value; } catch (error) { revokedError = error instanceof TypeError; }
      check(revokedError, 'revoked proxy throws');
      var invalidDescriptor = new Proxy({}, { getOwnPropertyDescriptor: function () { return null; } });
      var descriptorError = false;
      try { Reflect.getOwnPropertyDescriptor(invalidDescriptor, 'x'); }
      catch (error) { descriptorError = error instanceof TypeError; }
      check(descriptorError, 'null is not a descriptor absence result');
      var revokedCallable = Proxy.revocable(function () {}, {});
      revokedCallable.revoke();
      check(typeof revokedCallable.proxy === 'function', 'callable revoked proxy preserves typeof');
      check(Proxy.length === 2 && Proxy.name === 'Proxy' && Proxy.revocable.length === 2, 'metadata');
      check(Proxy.prototype === undefined, 'Proxy has no prototype property');
      var callError = false;
      try { Proxy({}, {}); } catch (error) { callError = error instanceof TypeError; }
      check(callError, 'Proxy constructor requires new');
      callError = false;
      try { new Proxy(1, {}); } catch (error) { callError = error instanceof TypeError; }
      check(callError, 'Proxy target must be an object');
      var invalidTrap = new Proxy({}, { get: 1 });
      callError = false;
      try { invalidTrap.x; } catch (error) { callError = error instanceof TypeError; }
      check(callError, 'non-callable trap is rejected');
      check(Proxy.revocable({}, {}).revoke.name === '' && Proxy.revocable({}, {}).revoke.length === 0,
        'revoker metadata');
      var iterationLog = [];
      var iterationProxy = new Proxy({ a: 1 }, {
        ownKeys: function (target) { iterationLog.push('keys'); return Reflect.ownKeys(target); },
        getPrototypeOf: function () { iterationLog.push('proto'); return {}; },
        getOwnPropertyDescriptor: function (target, key) {
          iterationLog.push('desc:' + key);
          return Reflect.getOwnPropertyDescriptor(target, key);
        }
      });
      for (var iterationKey in iterationProxy) iterationLog.push('body:' + iterationKey);
      check(iterationLog.join(',') === 'keys,proto,desc:a,body:a',
        'for-in interleaves proxy descriptor traps with loop body: ' + iterationLog.join(','));
      iterationLog = [];
      var iterationPrototype = { p: 1 };
      iterationProxy = new Proxy({ a: 1 }, {
        ownKeys: function (target) { iterationLog.push('keys'); return Reflect.ownKeys(target); },
        getPrototypeOf: function () { iterationLog.push('proto'); return iterationPrototype; },
        getOwnPropertyDescriptor: function (target, key) {
          iterationLog.push('desc:' + key);
          return Reflect.getOwnPropertyDescriptor(target, key);
        }
      });
      for (var inheritedKey in iterationProxy) iterationLog.push('body:' + inheritedKey);
      check(iterationLog.join(',') === 'keys,proto,desc:a,body:a,desc:p,proto,body:p',
        'for-in interleaves inherited proxy shadow checks');
      var receiverTarget = { get receiver() { return this; } };
      var receiverProxy = new Proxy(receiverTarget, {});
      var receiverChild = Object.create(receiverProxy);
      var explicitGetKey;
      var explicitGetCalls = 0;
      var explicitGetResult;
      var explicitReceiverProxy = new Proxy(receiverTarget, {
        get: function (target, key, receiver) {
          explicitGetCalls++;
          explicitGetKey = key;
          explicitGetResult = receiver;
          return receiver;
        }
      });
      var explicitReceiverChild = Object.create(explicitReceiverProxy);
      var explicitRead = explicitReceiverChild.receiver;
      var explicitCallsAfterNamedRead = explicitGetCalls;
      var computedRead = receiverChild['receiver'];
      var reflectRead = Reflect.get(receiverChild, 'receiver');
      var reflectExplicitRead = Reflect.get(explicitReceiverChild, 'receiver');
      var explicitPrototypeMatches = Object.getPrototypeOf(explicitReceiverChild) === explicitReceiverProxy;
      check(explicitRead === explicitReceiverChild && explicitCallsAfterNamedRead === 1 &&
          explicitGetKey === 'receiver' && typeof explicitGetKey === 'string' && explicitGetKey.length === 8 &&
          explicitGetResult === explicitReceiverChild && computedRead === receiverChild &&
          reflectRead === receiverChild && reflectExplicitRead === explicitReceiverChild &&
          explicitGetCalls === 2 && explicitPrototypeMatches,
        'inherited Proxy get diagnostics: explicit=' + (explicitRead === explicitReceiverChild) +
          ',namedTrapCalls=' + explicitCallsAfterNamedRead + ',totalTrapCalls=' + explicitGetCalls +
          ',keyIsReceiver=' + (explicitGetKey === 'receiver') +
          ',keyType=' + typeof explicitGetKey + ',trapReceiver=' + (explicitGetResult === explicitReceiverChild) +
          ',computed=' + (computedRead === receiverChild) + ',reflect=' + (reflectRead === receiverChild) +
          ',reflectExplicit=' + (reflectExplicitRead === explicitReceiverChild) +
          ',prototypeMatches=' + explicitPrototypeMatches);
      var inheritedSetTarget = {};
      var inheritedSetHandler = {};
      var inheritedSetCalls = 0;
      inheritedSetHandler.set = function (target, key, value, receiver) {
        inheritedSetCalls++;
        return target === inheritedSetTarget && key === 'value' && value === 9 && receiver === inheritedSetChild;
      };
      var inheritedSetProxy = new Proxy(inheritedSetTarget, inheritedSetHandler);
      var inheritedSetChild = Object.create(inheritedSetProxy);
      inheritedSetChild.value = 9;
      check(inheritedSetCalls === 1, 'inherited assignment dispatches Proxy [[Set]] with receiver');
      var setterTarget = {};
      var setterReceiver, setterValue, setterTrapCalls = 0;
      Object.defineProperty(setterTarget, 'accessor', { configurable: true, set: function (value) {
        setterReceiver = this; setterValue = value;
      } });
      var setterProxy = new Proxy(setterTarget, {
        set: function (target, key, value, receiver) {
          setterTrapCalls++;
          return Reflect.set(target, key, value, receiver);
        }
      });
      var setterChild = Object.create(setterProxy);
      setterChild.accessor = 11;
      check(setterTrapCalls === 1 && setterReceiver === setterChild && setterValue === 11,
        'inherited setter receives original receiver through Proxy [[Set]]');
      var readonlyTarget = {};
      Object.defineProperty(readonlyTarget, 'fixed', { value: 3, writable: false, configurable: true });
      var readonlyProxy = new Proxy(readonlyTarget, {});
      var readonlyChild = Object.create(readonlyProxy);
      readonlyChild.fixed = 12;
      check(readonlyChild.fixed === 3 && !Object.hasOwn(readonlyChild, 'fixed'),
        'Proxy [[Set]] preserves inherited non-writable property');
      var nestedSetCalls = [];
      var nestedSetTarget = {};
      var nestedInnerProxy = new Proxy(nestedSetTarget, {
        set: function (target, key, value, receiver) {
          nestedSetCalls.push('inner');
          return Reflect.set(target, key, value, receiver);
        }
      });
      var nestedOuterProxy = new Proxy(nestedInnerProxy, {
        set: function (target, key, value, receiver) {
          nestedSetCalls.push('outer');
          return Reflect.set(target, key, value, receiver);
        }
      });
      var nestedSetChild = Object.create(nestedOuterProxy);
      nestedSetChild.nested = 13;
      check(nestedSetCalls.join(',') === 'outer,inner' && nestedSetChild.nested === 13,
        'inherited assignment dispatches through nested Proxy targets');
      var outerSetKey = String.fromCharCode(80, 114, 111, 120, 121, 95, 79, 117, 116, 101, 114);
      var nestedSetKey = String.fromCharCode(80, 114, 111, 120, 121, 95, 73, 110, 110, 101, 114);
      var reentrantSetTarget = {};
      var reentrantSetChild;
      var reentrantSetMatched = false;
      var reentrantSetProxy = new Proxy({}, {
        set: function (target, key, value, receiver) {
          reentrantSetMatched = key === outerSetKey && value === 17 && receiver === reentrantSetChild;
          reentrantSetTarget[nestedSetKey] = 23;
          return reentrantSetMatched;
        }
      });
      reentrantSetChild = Object.create(reentrantSetProxy);
      reentrantSetChild[outerSetKey] = 17;
      check(reentrantSetMatched && reentrantSetTarget[nestedSetKey] === 23,
        'computed Proxy [[Set]] preserves the captured key through reentrant lookup');
      var throwSetMarker = {};
      var throwSetProxy = new Proxy({}, {
        set: function () {
          reentrantSetTarget[nestedSetKey] = 29;
          throw throwSetMarker;
        }
      });
      var throwSetChild = Object.create(throwSetProxy);
      var reentrantSetThrow = false;
      try { throwSetChild[outerSetKey] = 31; }
      catch (error) { reentrantSetThrow = error === throwSetMarker; }
      check(reentrantSetThrow && reentrantSetTarget[nestedSetKey] === 29,
        'computed Proxy [[Set]] preserves thrown values after reentrant lookup');
      var defineInvariantTarget = {};
      var defineInvariantProxy = new Proxy(defineInvariantTarget, {
        defineProperty: function (target) {
          Object.defineProperty(target, 'x', { configurable: false, writable: true });
          return true;
        }
      });
      invariantError = false;
      try { Reflect.defineProperty(defineInvariantProxy, 'x', { writable: false }); }
      catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'defineProperty invariant rejects writable to non-writable transition');
      var descriptorInvariantTarget = {};
      var descriptorInvariantProxy = new Proxy(descriptorInvariantTarget, {
        getOwnPropertyDescriptor: function (target) {
          Object.defineProperty(target, 'x', { configurable: false, writable: true });
          return { configurable: false, writable: false };
        }
      });
      invariantError = false;
      try { Object.getOwnPropertyDescriptor(descriptorInvariantProxy, 'x'); }
      catch (error) { invariantError = error instanceof TypeError; }
      check(invariantError, 'getOwnPropertyDescriptor invariant rejects writable target reported non-writable');
      check('length' in Array.prototype && Array.prototype.length === 0,
        'Array.prototype owns its standard length property');
      var prototypeTrapCalls = 0;
      var opaquePrototype = new Proxy({}, {
        getPrototypeOf: function () { prototypeTrapCalls++; throw new Error('unexpected getPrototypeOf'); }
      });
      Object.setPrototypeOf([], opaquePrototype);
      check(prototypeTrapCalls === 0, 'ordinary prototype cycle checking does not invoke Proxy traps');
      var cyclicTarget = {};
      var cyclicProxy = new Proxy(cyclicTarget, {});
      check(Reflect.setPrototypeOf(cyclicTarget, cyclicProxy),
        'ordinary prototype cycle checking treats Proxy as opaque');
      print('Proxy ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "Proxy ok\n"
    );
}
