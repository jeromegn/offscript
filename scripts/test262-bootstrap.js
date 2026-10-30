if (!Object.prototype.hasOwnProperty.call(globalThis, "print")) {
  Object.defineProperty(globalThis, "print", {
    value: function(value) { console.log(value); },
    writable: true, configurable: true, enumerable: false
  });
}
Object.defineProperty(globalThis, "$262", {
  value: (function host(global, apply, createRealm, evalScript, htmlDDA) {
    // Each realm's $262 uses that realm's ArrayBuffer operations, read before
    // any test code runs there.
    var transfer = global.ArrayBuffer.prototype.transfer;
    var detached = global.Object.getOwnPropertyDescriptor(global.ArrayBuffer.prototype, "detached").get;
    var defineProperty = global.Object.defineProperty;
    // evalScript runs in the realm of a function of that realm.
    var realmFunction = global.Object;
    var api = {
      global: global,
      // Reuse the guest's real ArrayBuffer transfer operation; this does not
      // emulate detached-buffer key support. DetachArrayBuffer has no
      // precondition, so detaching a detached buffer is a no-op.
      detachArrayBuffer: function(buffer, key) {
        if (key !== undefined) throw new TypeError("ArrayBuffer detach key is unsupported");
        if (apply(detached, buffer, [])) return;
        apply(transfer, buffer, [0]);
      }
    };
    // The structured executor binds its [[IsHTMLDDA]] object, its realm
    // constructor and its script evaluator to these const globals; other
    // executors lack them, and the runner then blocks such tests.
    if (htmlDDA !== undefined) api.IsHTMLDDA = htmlDDA;
    if (evalScript !== undefined) {
      api.evalScript = function(source) { return evalScript(realmFunction, source); };
    }
    if (createRealm !== undefined) {
      api.createRealm = function() {
        var other = createRealm();
        var otherApi = host(other, apply, createRealm, evalScript, undefined);
        defineProperty(other, "$262", { value: otherApi, writable: true, configurable: true, enumerable: false });
        return otherApi;
      };
    }
    return api;
  })(globalThis, Reflect.apply,
     (function() { try { return __fs_test262_create_realm; } catch (error) { return undefined; } })(),
     (function() { try { return __fs_test262_eval_script; } catch (error) { return undefined; } })(),
     (function() { try { return __fs_test262_html_dda; } catch (error) { return undefined; } })()),
  writable: true, configurable: true, enumerable: false
});
