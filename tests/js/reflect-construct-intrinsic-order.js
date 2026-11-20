for (const constructor of [TextDecoder, WebAssembly.CompileError]) {
  const seen = [];
  const prototype = {};
  const target = new Proxy(function () {}, {
    get(o, k, r) {
      if (k === 'prototype') { seen.push('prototype'); return prototype; }
      return Reflect.get(o, k, r);
    }
  });
  const arg = { toString() { seen.push('argument'); return 'utf-8'; } };
  const result = Reflect.construct(constructor, [arg], target);
  console.log(constructor.name, seen.join(','), Object.getPrototypeOf(result) === prototype);
}
