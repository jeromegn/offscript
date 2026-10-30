// Named reads of compact own properties use an inline slot-cache probe; any
// other object or layout must take the complete [[Get]].
function check(value, label) { if (!value) throw new Error(label); }

function read(o) { return o.shared; }
var layouts = [{ shared: 1 }, { a: 0, shared: 2 }, { a: 0, b: 0, shared: 3 }, { b: 0, a: 0, c: 0, shared: 4 }];
for (var round = 0; round < 200; round++) {
    var index = round % layouts.length;
    check(read(layouts[index]) === index + 1, 'same name at different slots ' + round);
}
check(read({ a: 1 }) === undefined && read(Object.create({ shared: 'proto' })) === 'proto', 'misses fall through to the prototype');

var changing = { shared: 'first' };
check(read(changing) === 'first', 'before deletion');
delete changing.shared;
check(read(changing) === undefined, 'after deletion');
Object.defineProperty(changing, 'shared', { get: function () { return 'getter'; }, configurable: true });
check(read(changing) === 'getter', 'accessor after the layout changed');

var frozen = Object.freeze({ shared: 'frozen' });
check(read(frozen) === 'frozen', 'frozen object');
var sealed = Object.seal({ x: 1, shared: 'sealed' });
check(read(sealed) === 'sealed', 'sealed object');

var date = new Date(0); date.shared = 'date';
var map = new Map(); map.shared = 'map';
var boxed = new Boolean(false); boxed.shared = 'boolean';
check(read(date) === 'date' && read(map) === 'map' && read(boxed) === 'boolean', 'objects with internal values');
var text = new String('abc'); text.shared = 'string';
check(read(text) === 'string' && text.length === 3 && text[1] === 'b', 'string wrapper');
var proxied = new Proxy({ shared: 'target' }, { get: function (t, k) { return k === 'shared' ? 'trap' : t[k]; } });
check(read(proxied) === 'trap', 'Proxy get trap');
function F() {} F.shared = 'function';
check(read(F) === 'function' && read([1]) === undefined && read('str') === undefined, 'non-Object receivers');
var threw = false;
try { read(null); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'null receiver throws');
print('compact read fast path ok');
