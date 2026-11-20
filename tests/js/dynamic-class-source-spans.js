if (typeof globalThis.eval === 'function') {
  const bare = 'class Bare { m() {} }';
  const rich = 'class {\r\n constructor() {}\n get x() { return 1; } set x(v) {}\n field = () => 2; static { this.fn = function blockFn() {}; } }';
  const body = '/*😀*/\u2028\u2029\r\n(function makeClasses() { ' + bare + '; return [Bare, ' + rich + ']; })';
  const make = new Function('return (' + body + ');');
  const byEval = new Function('src', 'return eval(src)');
  for (const factory of [make(), byEval(body), (0, eval)(body)]) {
    for (let i = 0; i < 5; i++) {
      const [Bare, Rich] = factory();
      const accessor = Object.getOwnPropertyDescriptor(Rich.prototype, 'x');
      const functions = [Bare, Bare.prototype.m, Rich, accessor.get, accessor.set, new Rich().field, Rich.fn];
      const sources = [bare, 'm() {}', rich, 'get x() { return 1; }', 'set x(v) {}', '() => 2', 'function blockFn() {}'];
      functions.forEach((f, index) => {
        if (f.toString() !== sources[index]) throw Error('source ' + index + ': ' + f.toString());
      });
    }
  }
}
console.log('dynamic class source spans ok');
