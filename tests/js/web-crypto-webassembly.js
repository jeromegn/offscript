(async () => {
  const bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
  const module = await WebAssembly.compile(bytes);
  const instance = new WebAssembly.Instance(module);
  const copiedModule = structuredClone(module);
  const key = await crypto.subtle.generateKey({name: 'HMAC', hash: 'SHA-256'}, false, ['sign', 'verify']);
  const copiedKey = structuredClone(key);
  const digest = await crypto.subtle.digest('SHA-256', new Uint8Array([1, 2, 3]));
  const signature = await crypto.subtle.sign('HMAC', copiedKey, new Uint8Array([1, 2, 3]));
  console.log(WebAssembly.validate(bytes), Object.keys(instance.exports).length,
    copiedModule instanceof WebAssembly.Module, copiedKey.type, copiedKey.extractable,
    digest.byteLength, signature.byteLength);
})();
