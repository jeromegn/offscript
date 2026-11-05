function check(value, expected) { if (value !== expected) throw new Error(value + ' !== ' + expected); }
class Methods {
  array([Local = class {}] = []) { return Local.name; }
  object({Local = class {}} = {}) { return Local.name; }
  static array([Local = class {}] = []) { return Local.name; }
  static object({Local = class {}} = {}) { return Local.name; }
}
function localPattern() { var [Local = class {}] = []; return Local.name; }
function assignmentPattern() { var Local; ({Local = class {}} = {}); return Local.name; }
for (var i = 0; i < 4; ++i) {
  var m = new Methods();
  check(m.array(), 'Local'); check(m.object(), 'Local');
  check(Methods.array(), 'Local'); check(Methods.object(), 'Local');
  check(localPattern(), 'Local'); check(assignmentPattern(), 'Local');
}
print('tier0 class pattern names ok');
