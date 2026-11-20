if (typeof globalThis.eval === 'function') {
  const src = '"use strict"; (function maker(B) { var C = class extends (new.target || B) {' +
    ' [new.target ? "constructed" : "called"]() { return 42; } }; return C; })';
  const direct = new Function('s', 'return eval(s)');
  function Base() {}
  function Alternate() {}
  const declaration = '"use strict"; (function maker(B) { class C extends (new.target || B) {' +
    ' [new.target ? "constructed" : "called"]() { return 42; } } return C; })';
  for (const maker of [(0, eval)(src), direct(src), (0, eval)(declaration), direct(declaration)]) {
    for (let i = 0; i < 6; i++) {
      const called = maker(Base);
      const constructed = new maker(Base);
      const alternate = Reflect.construct(maker, [Base], Alternate);
      if (Object.getPrototypeOf(called) !== Base || new called().called() !== 42 ||
          Object.getPrototypeOf(constructed) !== maker || new alternate().constructed() !== 42 ||
          Object.getPrototypeOf(alternate) !== Alternate) throw Error('class creation new.target');
    }
  }
}
console.log('eval class creation target ok');
