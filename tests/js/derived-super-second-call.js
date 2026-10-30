// A second super() in a derived constructor evaluates its arguments and runs the
// base constructor, then throws ReferenceError without rebinding `this`.
function check(value, label) { if (!value) throw new Error(label); }
class Base {
  constructor(a, b) { var o = new Object(); o.prp = a + b; return o; }
}
var calls = 0;
function tmp() { calls++; return 3; }
class Sub extends Base {
  constructor() {
    super(1, 2);
    var exn = null;
    var self = this;
    try { super(tmp(), 4); } catch (e) { exn = e; }
    check(exn instanceof ReferenceError, 'second super throws ReferenceError');
    check(calls === 1, 'second super evaluated its arguments');
    check(this === self, 'this is unchanged by the second super');
  }
}
var s = new Sub();
check(s.prp === 3, 'this keeps the first base object: ' + s.prp);
