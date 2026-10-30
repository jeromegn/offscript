if (!Object.prototype.hasOwnProperty.call(globalThis, "print")) {
  Object.defineProperty(globalThis, "print", {
    value: function(value) { console.log(value); },
    writable: true, configurable: true, enumerable: false
  });
}
Object.defineProperty(globalThis, "$262", {
  value: (function(transfer, detached, apply, htmlDDA) {
    var host = {
      global: globalThis,
      // Reuse the guest's real ArrayBuffer transfer operation; this does not
      // emulate detached-buffer key support. DetachArrayBuffer has no
      // precondition, so detaching a detached buffer is a no-op.
      detachArrayBuffer: function(buffer, key) {
        if (key !== undefined) throw new TypeError("ArrayBuffer detach key is unsupported");
        if (apply(detached, buffer, [])) return;
        apply(transfer, buffer, [0]);
      }
    };
    // The structured executor binds its [[IsHTMLDDA]] object to this const
    // global; other executors lack it, and the runner then blocks such tests.
    if (htmlDDA !== undefined) host.IsHTMLDDA = htmlDDA;
    return host;
  })(ArrayBuffer.prototype.transfer, Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, "detached").get, Reflect.apply,
     (function() { try { return __fs_test262_html_dda; } catch (error) { return undefined; } })()),
  writable: true, configurable: true, enumerable: false
});
