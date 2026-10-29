// Every kind of function is typeof "function", truthy, and not loosely equal
// to null or undefined; only a host [[IsHTMLDDA]] object differs, and
// ordinary programs cannot create one.
function check(value, label) { if (!value) throw new Error(label); }
var kinds = {
  declaration: function() {},
  arrow: () => {},
  asyncArrow: async () => {},
  async: async function() {},
  generator: function*() {},
  classConstructor: class {},
  method: ({ m() {} }).m,
  getter: Object.getOwnPropertyDescriptor({ get g() { return 1; } }, 'g').get,
  bound: function() {}.bind(null),
  builtin: Math.max,
  constructor: Map,
  boundBuiltin: Math.max.bind(null),
};
Object.keys(kinds).forEach(function(name) {
  var f = kinds[name];
  check(typeof f === 'function', name + ' typeof');
  check(!!f && Boolean(f) && (f ? true : false) && !(!f), name + ' truthy');
  check(f != null && f != undefined && null != f && undefined != f && !(f == null), name + ' loosely not nullish');
  check(f !== null && f !== undefined && f === f && (f ?? 0) === f, name + ' strictly not nullish');
});
