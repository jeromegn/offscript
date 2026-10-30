// new.target inside a class static block or static field initializer is
// undefined, at the top level and inside a function called with new.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}

var captured = 'unset';
class TopLevel { static { captured = new.target; } }
check(captured, undefined, 'top-level static block');

var viaArrow = 'unset';
class WithArrow { static { viaArrow = (() => new.target)(); } }
check(viaArrow, undefined, 'arrow in static block');

class Field { static value = new.target; }
check(Field.value, undefined, 'static field');

var insideFunction = 'unset';
function Constructor() {
  class Inner { static { insideFunction = new.target; } }
  return new.target;
}
check(new Constructor(), Constructor, 'constructor result');
check(insideFunction, undefined, 'static block inside a constructor call');

function plain() { return new.target; }
check(plain(), undefined, 'plain call');
check(typeof Reflect.construct(function () { return new.target; }, [], Constructor), 'function', 'construct');
print('static initializer new.target ok');
