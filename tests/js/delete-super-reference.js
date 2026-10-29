// `delete super.x` is always a ReferenceError, and in a derived constructor
// the `this` binding is read first, so the computed key is not evaluated
// before super() has returned.
function expectReferenceError(fn, label) {
  try { fn(); } catch (e) {
    if (!(e instanceof ReferenceError)) throw new Error(label + ': wrong error');
    return;
  }
  throw new Error(label + ': did not throw');
}

class AfterSuper extends Object {
  constructor() { super(); delete super.x; }
}
expectReferenceError(() => new AfterSuper(), 'after super()');

var baseCalled = false;
class Base { constructor() { baseCalled = true; } }
class BeforeSuper extends Base {
  constructor() { delete super[(super(), 0)]; }
}
expectReferenceError(() => new BeforeSuper(), 'before super()');
if (baseCalled) throw new Error('key expression was evaluated');

var evaluated = false;
class Method { m() { delete super[(evaluated = true, 'k')]; } }
expectReferenceError(() => new Method().m(), 'method');
if (!evaluated) throw new Error('method key expression was not evaluated');

class ThroughArrow extends Object {
  constructor() { super(); (() => { delete super.y; })(); }
}
expectReferenceError(() => new ThroughArrow(), 'arrow');
print('delete super reference ok');
