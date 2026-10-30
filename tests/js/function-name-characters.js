// Methods, accessors and functions named by arbitrary strings compile and
// behave: generated function names must survive any character in the name.
function eq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ': expected ' + JSON.stringify(expected) + ' but got ' + JSON.stringify(actual));
  }
}

var names = [
  'a b', 'x-y', 'tab\there', 'line\nbreak', 'a;b', 'a;; c', 'a(b)', 'a{b}', 'a,b',
  'a"b', "a'b", 'a\\b', 'a%b', 'a%20b', 'a#b', 'a:b', 'a.b', 'a=b', '@', '$', '$x',
  'get x', 'set x', 'é', 'ñandú', '日本語', 'ключ', '💩', 'a\u0000b', 'a b', '',
];

// Object literals: methods and accessors named by string literals.
var literal = {
  'a b'() { return 'method a b'; },
  'x-y'() { return 'method x-y'; },
  'a;b'() { return 'method a;b'; },
  'a(b)'() { return 'method a(b)'; },
  'a"b'() { return 'method a"b'; },
  'é'() { return 'method é'; },
  '日本語'() { return 'method 日本語'; },
  '💩'() { return 'method 💩'; },
  get 'g h'() { return 'getter g h'; },
  set 'g h'(v) { this.stored = v; },
  get 'ünï'() { return 'getter ünï'; },
  async 'a c'() { return 1; },
  *'g n'() { yield 'generator g n'; },
  async *'a g'() { yield 1; },
};
eq(literal['a b'](), 'method a b', 'object method with a space');
eq(literal['x-y'](), 'method x-y', 'object method with a hyphen');
eq(literal['a;b'](), 'method a;b', 'object method with a semicolon');
eq(literal['a(b)'](), 'method a(b)', 'object method with parentheses');
eq(literal['a"b'](), 'method a"b', 'object method with a quote');
eq(literal['é'](), 'method é', 'non-ASCII object method');
eq(literal['日本語'](), 'method 日本語', 'CJK object method');
eq(literal['💩'](), 'method 💩', 'astral object method');
eq(literal['g h'], 'getter g h', 'object getter');
literal['g h'] = 7;
eq(literal.stored, 7, 'object setter');
eq(literal['ünï'], 'getter ünï', 'non-ASCII getter');
eq(literal['a b'].name, 'a b', 'name of an object method');
eq(Object.getOwnPropertyDescriptor(literal, 'g h').get.name, 'get g h', 'name of a getter');
eq(Object.getOwnPropertyDescriptor(literal, 'g h').set.name, 'set g h', 'name of a setter');
eq(literal['g n']().next().value, 'generator g n', 'string-named generator');
eq(typeof literal['a g']().next, 'function', 'string-named async generator');
eq(typeof literal['a c']().then, 'function', 'string-named async method');

// Classes: instance and static methods, accessors, fields, and computed
// string keys, which name their functions the same way.
class C {
  'a b'() { return 'instance a b'; }
  static 'a b'() { return 'static a b'; }
  'x-y'() { return 'x-y'; }
  static 'x-y' = 'field x-y';
  static 'a b field' = 'field a b';
  'inst field' = 'instance field';
  get 'g h'() { return 'getter g h'; }
  set 'g h'(v) { this.stored = v; }
  static get 'é'() { return 'static getter é'; }
  static set 'é'(v) { C.storedEacute = v; }
  ['computed ' + 'key']() { return 'computed key'; }
  static ['sta' + 'tic key;']() { return 'static computed key'; }
  ['日本' + '語']() { return 'computed 日本語'; }
  async 'a c'() {}
  *'g n'() {}
  static async *'a g'() {}
}
var c = new C();
eq(c['a b'](), 'instance a b', 'class method with a space');
eq(C['a b'](), 'static a b', 'static class method with a space');
eq(c['x-y'](), 'x-y', 'class method with a hyphen');
eq(C['x-y'], 'field x-y', 'static field named like a method');
eq(C['a b field'], 'field a b', 'static field with a space');
eq(c['inst field'], 'instance field', 'instance field with a space');
eq(c['g h'], 'getter g h', 'class getter');
c['g h'] = 3;
eq(c.stored, 3, 'class setter');
eq(C['é'], 'static getter é', 'static non-ASCII getter');
C['é'] = 4;
eq(C.storedEacute, 4, 'static non-ASCII setter');
eq(c['computed key'](), 'computed key', 'computed string key with a space');
eq(C['static key;'](), 'static computed key', 'computed static key with a semicolon');
eq(c['日本語'](), 'computed 日本語', 'computed non-ASCII key');
eq(C.prototype['a b'].name, 'a b', 'name of a class method');
eq(C['a b'].name, 'a b', 'name of a static class method');
eq(C.prototype['computed key'].name, 'computed key', 'name of a computed method');
eq(Object.getOwnPropertyDescriptor(C.prototype, 'g h').get.name, 'get g h', 'name of a class getter');
eq(typeof C.prototype['g n'], 'function', 'string-named class generator');
eq(typeof C['a g'], 'function', 'string-named static async generator');

// Every name in the list works for all member kinds at once.
var built = {};
names.forEach(function (name, index) {
  var holder = {};
  Object.defineProperty(holder, name, { value: function () { return index; }, enumerable: true });
  built[index] = holder[name]();
});
names.forEach(function (name, index) { eq(built[index], index, 'defined via defineProperty: ' + JSON.stringify(name)); });
var computed = {};
names.forEach(function (name, index) {
  var object = { [name]() { return index; }, get [name + 'g']() { return index; } };
  eq(object[name](), index, 'computed method: ' + JSON.stringify(name));
  eq(object[name + 'g'], index, 'computed getter: ' + JSON.stringify(name));
  eq(object[name].name, name, 'computed method name: ' + JSON.stringify(name));
});

// Plain function and class names use the same generated names.
function é() { return 'declared é'; }
var expression = function 日本語() { return 'expression 日本語'; };
class Ünï { static m() { return 'class Ünï'; } }
eq(é(), 'declared é', 'declaration with a non-ASCII name');
eq(expression(), 'expression 日本語', 'function expression with a non-ASCII name');
eq(Ünï.m(), 'class Ünï', 'class with a non-ASCII name');
eq(expression.name, '日本語', 'name of a CJK function expression');
eq(Ünï.name, 'Ünï', 'name of a non-ASCII class');
// Two names that encode alike stay distinct.
var alike = { 'a b'() { return 1; }, 'a%20b'() { return 2; } };
eq(alike['a b']() + alike['a%20b'](), 3, 'names that encode alike');
