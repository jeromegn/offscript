if (!Object.prototype.hasOwnProperty.call(globalThis, "print")) {
  Object.defineProperty(globalThis, "print", {
    value: function(value) { console.log(value); },
    writable: true, configurable: true, enumerable: false
  });
}
Object.defineProperty(globalThis, "$262", {
  value: {
    global: globalThis,
    // Reuse the guest's real ArrayBuffer transfer operation; this does not
    // emulate any other host hooks or detached-buffer key support.
    detachArrayBuffer: (function(transfer, apply) {
      return function(buffer, key) {
        if (key !== undefined) throw new TypeError("ArrayBuffer detach key is unsupported");
        apply(transfer, buffer, [0]);
      };
    })(ArrayBuffer.prototype.transfer, Reflect.apply)
  },
  writable: true, configurable: true, enumerable: false
});
