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
    // DetachArrayBuffer has no precondition, so detaching a detached buffer
    // is a no-op.
    detachArrayBuffer: (function(transfer, detached, apply) {
      return function(buffer, key) {
        if (key !== undefined) throw new TypeError("ArrayBuffer detach key is unsupported");
        if (apply(detached, buffer, [])) return;
        apply(transfer, buffer, [0]);
      };
    })(ArrayBuffer.prototype.transfer, Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, "detached").get, Reflect.apply)
  },
  writable: true, configurable: true, enumerable: false
});
